use std::path::PathBuf;
use std::str::FromStr;

/// AI upscaling and HDR conversion of videos by a helper program.
#[derive(knuffel::Decode, Debug, Default, Clone, PartialEq)]
pub struct VideoEnhancement {
    /// Program that runs the models. Nothing happens without it.
    #[knuffel(child, unwrap(argument))]
    pub helper: Option<PathBuf>,
    /// Upscale videos shown larger than they are.
    #[knuffel(child)]
    pub super_resolution: bool,
    #[knuffel(child, unwrap(argument, str), default)]
    pub quality: VideoQuality,
    /// Convert SDR videos while the output is in HDR.
    #[knuffel(child)]
    pub hdr: bool,
    /// Show what is active in the corner of the video.
    #[knuffel(child)]
    pub indicator: bool,
}

impl VideoEnhancement {
    pub fn is_on(&self) -> bool {
        self.helper.is_some() && (self.super_resolution || self.hdr)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum VideoQuality {
    Low = 1,
    #[default]
    Medium = 2,
    High = 3,
    Ultra = 4,
}

impl FromStr for VideoQuality {
    type Err = miette::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "low" => Ok(Self::Low),
            "medium" => Ok(Self::Medium),
            "high" => Ok(Self::High),
            "ultra" => Ok(Self::Ultra),
            _ => Err(miette::miette!(
                r#"invalid video quality, can be "low", "medium", "high" or "ultra""#
            )),
        }
    }
}
