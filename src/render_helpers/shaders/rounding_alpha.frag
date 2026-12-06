@ROUNDING_ALPHA_IMPL@

float niri_rounding_alpha(vec2 coords, vec2 size, vec4 corner_radius, float corner_exponent) {
    // An exponent of 0 selects Apple's continuous corners, whose curves ease into the edges
    // over 1.528 times the radius. Like Apple, shrink the radius so that they fit.
    float extent = 1.0;
    if (corner_exponent < 0.5) {
        extent = 1.52866483;
        corner_radius = min(corner_radius, vec4(min(size.x, size.y) * 0.5 / extent));
    }
    vec4 box = corner_radius * extent;

    // Distances from the two edges that meet at the corner. Going clockwise, x is the
    // distance from the edge that runs into the corner, y from the edge that leaves it.
    vec2 inset;
    float radius;

    if (coords.x < box.x && coords.y < box.x) {
        radius = corner_radius.x;
        inset = coords;
    } else if (size.x - box.y < coords.x && coords.y < box.y) {
        radius = corner_radius.y;
        inset = vec2(coords.y, size.x - coords.x);
    } else if (size.x - box.z < coords.x && size.y - box.z < coords.y) {
        radius = corner_radius.z;
        inset = size - coords;
    } else if (coords.x < box.w && size.y - box.w < coords.y) {
        radius = corner_radius.w;
        inset = vec2(size.y - coords.y, coords.x);
    } else {
        return 1.0;
    }

    return niri_rounding_alpha_impl(inset, radius, corner_exponent);
}
