//! Color correction through the KMS CRTC color pipeline: `DEGAMMA_LUT` → `CTM` → `GAMMA_LUT`.
//!
//! The rendered image is treated as sRGB-primaries content encoded with the input transfer
//! function. `DEGAMMA_LUT` linearizes it, `CTM` converts linear sRGB into linear display-native
//! RGB, and `GAMMA_LUT` re-encodes it with the inverse of the display transfer function, followed
//! by the wlr-gamma-control ramp, if any.

use niri_config::output::ColorCorrection as ColorCorrectionConfig;
use niri_config::{Chromaticity, TransferFunction};

pub type Mat3 = [[f64; 3]; 3];

/// One entry of a KMS color LUT, `struct drm_color_lut`.
#[allow(non_camel_case_types)]
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct drm_color_lut {
    pub red: u16,
    pub green: u16,
    pub blue: u16,
    pub reserved: u16,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Primaries {
    pub red: Chromaticity,
    pub green: Chromaticity,
    pub blue: Chromaticity,
    pub white: Chromaticity,
}

pub const D65: Chromaticity = Chromaticity {
    x: 0.3127,
    y: 0.3290,
};

impl Primaries {
    pub const SRGB: Self = Self {
        red: Chromaticity { x: 0.64, y: 0.33 },
        green: Chromaticity { x: 0.30, y: 0.60 },
        blue: Chromaticity { x: 0.15, y: 0.06 },
        white: D65,
    };
}

/// Primaries as reported by the display. Any of them may be missing or invalid.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EdidPrimaries {
    pub red: Option<Chromaticity>,
    pub green: Option<Chromaticity>,
    pub blue: Option<Chromaticity>,
    pub white: Option<Chromaticity>,
}

/// A fully resolved color correction, ready to be turned into KMS blobs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorCorrection {
    pub primaries: Primaries,
    /// Linear sRGB → linear display RGB.
    pub matrix: Mat3,
    pub input_transfer: TransferFunction,
    pub display_transfer: TransferFunction,
}

impl ColorCorrection {
    /// Resolves the config against the display's EDID. Returns `Ok(None)` when disabled.
    pub fn resolve(
        config: &ColorCorrectionConfig,
        edid: &EdidPrimaries,
    ) -> Result<Option<Self>, String> {
        if config.off {
            return Ok(None);
        }

        let pick = |name: &str, manual: Option<Chromaticity>, edid: Option<Chromaticity>| {
            manual
                .or(edid.filter(|c| c.is_valid()))
                .ok_or_else(|| format!("EDID has no valid {name} primary; set `{name}` manually"))
        };
        let primaries = Primaries {
            red: pick("red", config.red, edid.red)?,
            green: pick("green", config.green, edid.green)?,
            blue: pick("blue", config.blue, edid.blue)?,
            // EDID 1.4 says the default white point is D65 when it is not listed.
            white: config
                .white
                .or(edid.white.filter(|c| c.is_valid()))
                .unwrap_or(D65),
        };

        let matrix = srgb_to_display(&primaries)
            .ok_or_else(|| format!("display primaries are degenerate: {primaries:?}"))?;

        Ok(Some(Self {
            primaries,
            matrix,
            input_transfer: config.input_transfer(),
            display_transfer: config.display_transfer(),
        }))
    }
}

/// Chromaticity → XYZ with Y = 1.
fn to_xyz(c: Chromaticity) -> [f64; 3] {
    [c.x / c.y, 1., (1. - c.x - c.y) / c.y]
}

pub fn mul(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut out = [[0.; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

pub fn mul_vec(a: &Mat3, v: [f64; 3]) -> [f64; 3] {
    a.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

pub fn invert(m: &Mat3) -> Option<Mat3> {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    let co = [
        [e * i - f * h, c * h - b * i, b * f - c * e],
        [f * g - d * i, a * i - c * g, c * d - a * f],
        [d * h - e * g, b * g - a * h, a * e - b * d],
    ];
    let det = a * co[0][0] + b * co[1][0] + c * co[2][0];
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    Some(co.map(|row| row.map(|v| v / det)))
}

/// Linear RGB → XYZ for the given primaries, normalized so that RGB white has Y = 1.
pub fn rgb_to_xyz(p: &Primaries) -> Option<Mat3> {
    if ![p.red, p.green, p.blue, p.white]
        .iter()
        .all(|c| c.is_valid())
    {
        return None;
    }

    let [r, g, b] = [to_xyz(p.red), to_xyz(p.green), to_xyz(p.blue)];
    let m = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    let s = mul_vec(&invert(&m)?, to_xyz(p.white));
    // A white point outside the gamut triangle would need a negative primary.
    if s.iter().any(|&v| v <= 0.) {
        return None;
    }
    Some(m.map(|row| [row[0] * s[0], row[1] * s[1], row[2] * s[2]]))
}

const BRADFORD: Mat3 = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
];

/// Bradford chromatic adaptation from `src` white to `dst` white, in XYZ.
pub fn bradford_adaptation(src: Chromaticity, dst: Chromaticity) -> Mat3 {
    let s = mul_vec(&BRADFORD, to_xyz(src));
    let d = mul_vec(&BRADFORD, to_xyz(dst));
    let scale = [
        [d[0] / s[0], 0., 0.],
        [0., d[1] / s[1], 0.],
        [0., 0., d[2] / s[2]],
    ];
    let inv = invert(&BRADFORD).unwrap();
    mul(&inv, &mul(&scale, &BRADFORD))
}

/// Linear sRGB → linear display RGB, mapping sRGB white onto the display's white (relative
/// colorimetric), so that every row sums to 1 and grays pass through unchanged.
pub fn srgb_to_display(display: &Primaries) -> Option<Mat3> {
    let src = rgb_to_xyz(&Primaries::SRGB)?;
    let dst = invert(&rgb_to_xyz(display)?)?;
    let adapt = bradford_adaptation(Primaries::SRGB.white, display.white);
    Some(mul(&dst, &mul(&adapt, &src)))
}

/// Encodes a matrix as `struct drm_color_ctm`: row-major S31.32 sign-magnitude.
pub fn ctm_to_drm(m: &Mat3) -> [u64; 9] {
    let mut out = [0; 9];
    for (o, &v) in out.iter_mut().zip(m.as_flattened()) {
        let magnitude = (v.abs() * (1u64 << 32) as f64).round();
        let magnitude = (magnitude as u64).min((1 << 63) - 1);
        *o = if v < 0. && magnitude != 0 {
            magnitude | (1 << 63)
        } else {
            magnitude
        };
    }
    out
}

/// Encoded signal → linear light.
pub fn eotf(tf: TransferFunction, v: f64) -> f64 {
    let v = v.clamp(0., 1.);
    match tf {
        TransferFunction::Srgb => {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        TransferFunction::Gamma(g) => v.powf(g),
    }
}

/// Linear light → encoded signal.
pub fn inverse_eotf(tf: TransferFunction, l: f64) -> f64 {
    let l = l.clamp(0., 1.);
    match tf {
        TransferFunction::Srgb => {
            if l <= 0.0031308 {
                l * 12.92
            } else {
                1.055 * l.powf(1. / 2.4) - 0.055
            }
        }
        TransferFunction::Gamma(g) => l.powf(1. / g),
    }
}

fn to_u16(v: f64) -> u16 {
    (v.clamp(0., 1.) * 65535.).round() as u16
}

fn grey(v: f64) -> drm_color_lut {
    let v = to_u16(v);
    drm_color_lut {
        red: v,
        green: v,
        blue: v,
        reserved: 0,
    }
}

/// Positions of the `size` LUT entries, evenly spaced over [0, 1].
fn lut_inputs(size: usize) -> impl Iterator<Item = f64> {
    let denom = size.saturating_sub(1).max(1) as f64;
    (0..size).map(move |i| i as f64 / denom)
}

pub fn degamma_lut(tf: TransferFunction, size: usize) -> Vec<drm_color_lut> {
    lut_inputs(size).map(|x| grey(eotf(tf, x))).collect()
}

/// Converts a wlr-gamma-control ramp (all red, then all green, then all blue) into LUT entries.
pub fn ramp_to_lut(ramp: &[u16]) -> Vec<drm_color_lut> {
    let size = ramp.len() / 3;
    let (red, rest) = ramp.split_at(size);
    let (green, blue) = rest.split_at(size);
    (0..size)
        .map(|i| drm_color_lut {
            red: red[i],
            green: green[i],
            blue: blue[i],
            reserved: 0,
        })
        .collect()
}

/// Samples one channel of a ramp at `x` in [0, 1] with linear interpolation, like KMS does.
fn sample_ramp(channel: &[u16], x: f64) -> f64 {
    let last = channel.len() - 1;
    let pos = x.clamp(0., 1.) * last as f64;
    let i = (pos.floor() as usize).min(last.saturating_sub(1));
    let frac = pos - i as f64;
    let a = f64::from(channel[i]);
    let b = f64::from(channel[(i + 1).min(last)]);
    (a + (b - a) * frac) / 65535.
}

/// Inverse display EOTF followed by the client gamma ramp, if any.
///
/// The ramp comes last so that it keeps acting on the signal sent to the display, as it did
/// without color correction.
pub fn gamma_lut(
    tf: TransferFunction,
    size: usize,
    client_ramp: Option<&[u16]>,
) -> Vec<drm_color_lut> {
    let ramp = client_ramp.filter(|r| r.len() >= 6 && r.len() % 3 == 0);
    lut_inputs(size)
        .map(|x| {
            let v = inverse_eotf(tf, x);
            let Some(ramp) = ramp else {
                return grey(v);
            };
            let n = ramp.len() / 3;
            drm_color_lut {
                red: to_u16(sample_ramp(&ramp[..n], v)),
                green: to_u16(sample_ramp(&ramp[n..2 * n], v)),
                blue: to_u16(sample_ramp(&ramp[2 * n..], v)),
                reserved: 0,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::iter::zip;

    use super::*;

    const P3_D65: Primaries = Primaries {
        red: Chromaticity { x: 0.680, y: 0.320 },
        green: Chromaticity { x: 0.265, y: 0.690 },
        blue: Chromaticity { x: 0.150, y: 0.060 },
        white: D65,
    };

    fn assert_mat_eq(a: &Mat3, b: &Mat3, eps: f64) {
        for i in 0..3 {
            for j in 0..3 {
                assert!(
                    (a[i][j] - b[i][j]).abs() < eps,
                    "[{i}][{j}]: {} vs {}\n{a:?}\n{b:?}",
                    a[i][j],
                    b[i][j]
                );
            }
        }
    }

    const IDENTITY: Mat3 = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];

    #[test]
    fn srgb_to_xyz_matches_iec_61966() {
        let m = rgb_to_xyz(&Primaries::SRGB).unwrap();
        let expected = [
            [0.4124, 0.3576, 0.1805],
            [0.2126, 0.7152, 0.0722],
            [0.0193, 0.1192, 0.9505],
        ];
        assert_mat_eq(&m, &expected, 1e-3);
    }

    #[test]
    fn srgb_display_is_identity() {
        let m = srgb_to_display(&Primaries::SRGB).unwrap();
        assert_mat_eq(&m, &IDENTITY, 1e-9);
    }

    #[test]
    fn srgb_to_display_p3() {
        // Linear sRGB → Display P3, as published by e.g. WebKit and colour-science.
        let expected = [
            [0.8225, 0.1774, 0.0000],
            [0.0332, 0.9669, 0.0000],
            [0.0171, 0.0724, 0.9108],
        ];
        let m = srgb_to_display(&P3_D65).unwrap();
        assert_mat_eq(&m, &expected, 1e-3);
    }

    #[test]
    fn wider_gamut_has_no_negative_coefficients() {
        let m = srgb_to_display(&P3_D65).unwrap();
        assert!(m.as_flattened().iter().all(|&v| v > -1e-9), "{m:?}");
    }

    #[test]
    fn rows_sum_to_one_with_any_white() {
        let white = Chromaticity { x: 0.300, y: 0.320 };
        let display = Primaries { white, ..P3_D65 };
        let m = srgb_to_display(&display).unwrap();
        for row in m {
            assert!((row.iter().sum::<f64>() - 1.).abs() < 1e-9, "{m:?}");
        }
    }

    #[test]
    fn bradford_d65_to_d50() {
        // Bruce Lindbloom's Bradford D65 → D50 matrix; his white points differ slightly from
        // the xy values used here.
        let d50 = Chromaticity {
            x: 0.3457,
            y: 0.3585,
        };
        let expected = [
            [1.0478, 0.0229, -0.0501],
            [0.0295, 0.9905, -0.0170],
            [-0.0092, 0.0150, 0.7521],
        ];
        assert_mat_eq(&bradford_adaptation(D65, d50), &expected, 2e-3);
        assert_mat_eq(&bradford_adaptation(D65, D65), &IDENTITY, 1e-9);
    }

    #[test]
    fn degenerate_primaries_are_rejected() {
        let collinear = Primaries {
            red: Chromaticity { x: 0.6, y: 0.3 },
            green: Chromaticity { x: 0.4, y: 0.4 },
            blue: Chromaticity { x: 0.2, y: 0.5 },
            white: D65,
        };
        assert!(srgb_to_display(&collinear).is_none());

        let white_outside = Primaries {
            white: Chromaticity { x: 0.1, y: 0.8 },
            ..Primaries::SRGB
        };
        assert!(srgb_to_display(&white_outside).is_none());

        let zero = Primaries {
            red: Chromaticity { x: 0., y: 0. },
            ..Primaries::SRGB
        };
        assert!(srgb_to_display(&zero).is_none());
    }

    #[test]
    fn invert_roundtrip() {
        let m = rgb_to_xyz(&P3_D65).unwrap();
        assert_mat_eq(&mul(&m, &invert(&m).unwrap()), &IDENTITY, 1e-9);
    }

    #[test]
    fn ctm_encoding() {
        let m = [[1., -0.5, 0.], [-0., 2.25, 1e-12], [-1e-12, 0.1, -3.]];
        let ctm = ctm_to_drm(&m);
        assert_eq!(ctm[0], 1 << 32);
        assert_eq!(ctm[1], (1 << 63) | (1 << 31));
        assert_eq!(ctm[2], 0);
        assert_eq!(ctm[3], 0, "negative zero must not set the sign bit");
        assert_eq!(ctm[4], (2 << 32) | (1 << 30));
        assert_eq!(ctm[5], 0);
        assert_eq!(ctm[6], 0, "tiny negatives round to plain zero");
        assert_eq!(ctm[7], 429496730);
        assert_eq!(ctm[8], (1 << 63) | (3 << 32));
    }

    #[test]
    fn transfer_functions_roundtrip() {
        for tf in [
            TransferFunction::Srgb,
            TransferFunction::Gamma(2.2),
            TransferFunction::Gamma(2.4),
        ] {
            for i in 0..=1000 {
                let v = f64::from(i) / 1000.;
                let back = inverse_eotf(tf, eotf(tf, v));
                assert!((back - v).abs() < 1e-9, "{tf:?} {v} {back}");
            }
        }
    }

    #[test]
    fn srgb_transfer_known_values() {
        let tf = TransferFunction::Srgb;
        assert!((eotf(tf, 0.04045) - 0.0031308).abs() < 1e-6);
        assert!((eotf(tf, 0.5) - 0.214041).abs() < 1e-6);
        assert!((inverse_eotf(tf, 0.18) - 0.461356).abs() < 1e-6);
        assert_eq!(eotf(tf, -1.), 0.);
        assert_eq!(eotf(tf, 2.), 1.);
    }

    #[test]
    fn degamma_lut_shape() {
        let lut = degamma_lut(TransferFunction::Gamma(2.2), 1024);
        assert_eq!(lut.len(), 1024);
        assert_eq!(lut[0], grey(0.));
        assert_eq!(lut[1023], grey(1.));
        assert!(lut.windows(2).all(|w| w[0].red <= w[1].red));
        assert!(lut.iter().all(|e| e.red == e.green && e.green == e.blue));
        assert_eq!(lut[512].red, to_u16((512f64 / 1023.).powf(2.2)));
    }

    #[test]
    fn gamma_lut_without_ramp() {
        let lut = gamma_lut(TransferFunction::Srgb, 4096, None);
        assert_eq!(lut.len(), 4096);
        assert_eq!(lut[0], grey(0.));
        assert_eq!(lut[4095], grey(1.));
        assert!(lut.windows(2).all(|w| w[0].red <= w[1].red));
    }

    fn linear_ramp(size: usize) -> Vec<u16> {
        let one: Vec<u16> = lut_inputs(size).map(to_u16).collect();
        [one.clone(), one.clone(), one].concat()
    }

    #[test]
    fn identity_ramp_does_not_change_gamma_lut() {
        let tf = TransferFunction::Gamma(2.2);
        let plain = gamma_lut(tf, 1024, None);
        let ramp = linear_ramp(1024);
        let composed = gamma_lut(tf, 1024, Some(&ramp));
        for (a, b) in zip(&plain, &composed) {
            assert!(a.red.abs_diff(b.red) <= 1, "{a:?} {b:?}");
            assert!(a.blue.abs_diff(b.blue) <= 1, "{a:?} {b:?}");
        }
    }

    #[test]
    fn ramp_is_applied_after_display_transfer() {
        let tf = TransferFunction::Gamma(2.2);
        let size = 256;
        // Night-light-like ramp: full red, 80% green, 50% blue.
        let one: Vec<f64> = lut_inputs(size).collect();
        let ramp: Vec<u16> = [1., 0.8, 0.5]
            .iter()
            .flat_map(|k| one.iter().map(move |v| to_u16(v * k)))
            .collect();

        let lut = gamma_lut(tf, 1024, Some(&ramp));
        for (i, x) in lut_inputs(1024).enumerate() {
            let signal = inverse_eotf(tf, x);
            let e = lut[i];
            assert!(e.red.abs_diff(to_u16(signal)) <= 1);
            assert!(e.green.abs_diff(to_u16(signal * 0.8)) <= 1);
            assert!(e.blue.abs_diff(to_u16(signal * 0.5)) <= 1);
        }
    }

    #[test]
    fn invalid_ramp_is_ignored() {
        let tf = TransferFunction::Srgb;
        let plain = gamma_lut(tf, 16, None);
        assert_eq!(gamma_lut(tf, 16, Some(&[1, 2, 3, 4])), plain);
        assert_eq!(gamma_lut(tf, 16, Some(&[])), plain);
    }

    #[test]
    fn ramp_to_lut_keeps_channel_order() {
        let lut = ramp_to_lut(&[1, 2, 10, 20, 100, 200]);
        assert_eq!(
            lut,
            [
                drm_color_lut {
                    red: 1,
                    green: 10,
                    blue: 100,
                    reserved: 0
                },
                drm_color_lut {
                    red: 2,
                    green: 20,
                    blue: 200,
                    reserved: 0
                },
            ]
        );
    }

    /// Simulates the hardware pipeline on a grey of `code` at `bits` depth: interpolated
    /// DEGAMMA_LUT, identity CTM, interpolated GAMMA_LUT. Returns the output in codes.
    fn simulate_grey(tf: TransferFunction, size: usize, bits: u32, code: u32) -> f64 {
        let max = f64::from((1 << bits) - 1);
        let to_channel = |lut: &[drm_color_lut]| lut.iter().map(|e| e.red).collect::<Vec<_>>();
        let degamma = to_channel(&degamma_lut(tf, size));
        let gamma = to_channel(&gamma_lut(tf, size, None));
        let linear = sample_ramp(&degamma, f64::from(code) / max);
        sample_ramp(&gamma, linear) * max
    }

    #[test]
    fn pipeline_precision_with_1024_entry_luts() {
        let tf = TransferFunction::Gamma(2.2);
        let mut worst = 0f64;
        for code in 0..=255 {
            let out = simulate_grey(tf, 1024, 8, code);
            let err = out - f64::from(code);
            // Mid-tones and highlights are exact to well under one code.
            if code >= 24 {
                assert!(err.abs() < 0.5, "code {code}: {out}");
            }
            // Uniformly spaced GAMMA_LUT inputs undersample the steep start of the inverse
            // EOTF, so near-black codes get crushed. This bounds that known limitation.
            assert!(err <= 0.5 && err > -3.2, "code {code}: {out}");
            worst = worst.min(err);
        }
        assert!(
            worst < -2.5,
            "expected the known shadow crush, worst {worst}"
        );

        assert_eq!(simulate_grey(tf, 1024, 8, 0), 0.);
        assert!((simulate_grey(tf, 1024, 8, 255) - 255.).abs() < 1e-9);
    }

    #[test]
    fn resolve_uses_overrides_then_edid() {
        let edid = EdidPrimaries {
            red: Some(P3_D65.red),
            green: Some(P3_D65.green),
            blue: Some(P3_D65.blue),
            white: None,
        };
        let manual_red = Chromaticity { x: 0.69, y: 0.30 };
        let config = ColorCorrectionConfig {
            red: Some(manual_red),
            ..Default::default()
        };
        let cc = ColorCorrection::resolve(&config, &edid).unwrap().unwrap();
        assert_eq!(cc.primaries.red, manual_red);
        assert_eq!(cc.primaries.green, P3_D65.green);
        assert_eq!(cc.primaries.white, D65);
        assert_eq!(cc.input_transfer, TransferFunction::Gamma(2.2));
        assert_eq!(cc.display_transfer, TransferFunction::Gamma(2.2));
    }

    #[test]
    fn resolve_transfers_are_independent() {
        let config = ColorCorrectionConfig {
            input_transfer: Some(TransferFunction::Srgb),
            display_transfer: Some(TransferFunction::Gamma(2.4)),
            red: Some(P3_D65.red),
            green: Some(P3_D65.green),
            blue: Some(P3_D65.blue),
            ..Default::default()
        };
        let cc = ColorCorrection::resolve(&config, &EdidPrimaries::default())
            .unwrap()
            .unwrap();
        assert_eq!(cc.input_transfer, TransferFunction::Srgb);
        assert_eq!(cc.display_transfer, TransferFunction::Gamma(2.4));

        let config = ColorCorrectionConfig {
            display_transfer: None,
            ..config
        };
        let cc = ColorCorrection::resolve(&config, &EdidPrimaries::default())
            .unwrap()
            .unwrap();
        assert_eq!(cc.display_transfer, TransferFunction::Srgb);
    }

    #[test]
    fn resolve_errors_and_off() {
        let edid = EdidPrimaries {
            red: Some(Chromaticity { x: 0., y: 0. }),
            green: Some(P3_D65.green),
            blue: Some(P3_D65.blue),
            white: None,
        };
        let err = ColorCorrection::resolve(&ColorCorrectionConfig::default(), &edid).unwrap_err();
        assert!(err.contains("red"), "{err}");

        let off = ColorCorrectionConfig {
            off: true,
            ..Default::default()
        };
        assert_eq!(ColorCorrection::resolve(&off, &edid), Ok(None));
    }
}
