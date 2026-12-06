// Apple's continuous corners, from the path PaintCode reverse-engineered from iOS 7:
// https://www.paintcodeapp.com/blogpost/code-for-ios-7-rounded-rectangles
//
// Coordinates are in units of the radius, measured from the corner along the edges. Going
// clockwise, the path leaves the edge that runs into the corner with a cubic and a short
// line, follows a near-circular arc, and joins the next edge with a cubic from the arc's
// end. Over its half of the corner, each edge's curve is a function n(s) of the distance s
// along that edge, with slope between 0 and -1.

float niri_cubic(float p0, float p1, float p2, float p3, float t) {
    float mt = 1.0 - t;
    return mt * mt * mt * p0 + 3.0 * mt * t * (mt * p1 + t * p2) + t * t * t * p3;
}

float niri_cubic_derivative(float p0, float p1, float p2, float p3, float t) {
    float mt = 1.0 - t;
    return 3.0 * (mt * mt * (p1 - p0) + 2.0 * mt * t * (p2 - p1) + t * t * (p3 - p2));
}

// Finds the t at which a cubic whose x strictly decreases from x0 to x3 reaches x.
float niri_cubic_solve(float x0, float x1, float x2, float x3, float x) {
    float t = clamp((x0 - x) / (x0 - x3), 0.0, 1.0);
    for (int i = 0; i < 4; i++) {
        float f = niri_cubic(x0, x1, x2, x3, t) - x;
        t = clamp(t - f / niri_cubic_derivative(x0, x1, x2, x3, t), 0.0, 1.0);
    }
    return t;
}

// Returns n(s) and its slope. `entry` picks the curve along the edge that runs into the
// corner; the other one has no line and starts its cubic at the arc's end.
vec2 niri_continuous_curve(float s, bool entry) {
    vec2 p3 = entry ? vec2(0.66993427, 0.06549600) : vec2(0.63149399, 0.07491100);

    if (1.52866483 <= s) {
        return vec2(0.0);
    }

    if (p3.x <= s) {
        // The cubic leaving the edge: its control points lie on the edge, so n = p3.y * t^3.
        float t = niri_cubic_solve(1.52866483, 1.08849323, 0.86840689, p3.x, s);
        float dx = niri_cubic_derivative(1.52866483, 1.08849323, 0.86840689, p3.x, t);
        return vec2(p3.y * t * t * t, 3.0 * p3.y * t * t / dx);
    }

    if (0.63149399 <= s) {
        // The line, only reached on the entry side.
        float slope = (0.07491100 - 0.06549600) / (0.63149399 - 0.66993427);
        return vec2(0.06549600 + (s - 0.66993427) * slope, slope);
    }

    // The arc, followed past the diagonal too, so that points near the corner get the right
    // distance.
    float t = niri_cubic_solve(0.63149399, 0.37282392, 0.16906013, 0.07491176, s);
    float n = niri_cubic(0.07491100, 0.16905899, 0.37282401, 0.63149399, t);
    float dx = niri_cubic_derivative(0.63149399, 0.37282392, 0.16906013, 0.07491176, t);
    float dn = niri_cubic_derivative(0.07491100, 0.16905899, 0.37282401, 0.63149399, t);
    return vec2(n, dn / dx);
}

// Inset of the outline from one edge at distance n from the other, for shadows, which don't
// tell the corners apart. Mirrors the cubic joining the other edge past the arc's end.
float niri_continuous_inset(float n) {
    if (n < 0.07491100) {
        float t = pow(n / 0.07491100, 1.0 / 3.0);
        return niri_cubic(1.52866483, 1.08849323, 0.86840689, 0.63149399, t);
    }

    return niri_continuous_curve(n, false).x;
}

float niri_continuous_dist(vec2 inset, float radius) {
    vec2 p = inset / max(radius, 0.0001);
    // Fold onto the half of the corner along the nearer edge.
    float s = max(p.x, p.y);
    float n = min(p.x, p.y);
    vec2 curve = niri_continuous_curve(s, p.x <= p.y);
    return (curve.x - n) * radius / sqrt(1.0 + curve.y * curve.y);
}

float niri_superellipse_dist(vec2 inset, float radius, float exponent) {
    vec2 delta = max(vec2(radius) - inset, 0.0);

    if (abs(exponent - 2.0) < 0.001) {
        return length(delta) - radius;
    }

    if (abs(exponent - 1.0) < 0.001) {
        return delta.x + delta.y - radius;
    }

    vec2 normalized = delta / max(radius, 0.0001);
    float lp_norm = pow(pow(normalized.x, exponent) + pow(normalized.y, exponent), 1.0 / exponent);
    return (lp_norm - 1.0) * radius;
}

float niri_rounding_alpha_impl(vec2 inset, float radius, float corner_exponent) {
    float dist;
    if (corner_exponent < 0.5) {
        dist = niri_continuous_dist(inset, radius);
    } else {
        dist = niri_superellipse_dist(inset, radius, max(corner_exponent, 0.01));
    }
    float half_px = 0.5 / niri_scale;
    return 1.0 - smoothstep(-half_px, half_px, dist);
}
