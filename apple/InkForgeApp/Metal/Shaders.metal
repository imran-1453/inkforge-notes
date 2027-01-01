// Ink shaders: ribbons, stamps, the two-texture compositor and the ephemeral overlay.
//
// Every colour is premultiplied and display-encoded, so render targets must be non-sRGB
// (bgra8Unorm). Only features of Metal 3.1 are used, the newest version iOS 17 can load.

#include "ShaderTypes.h"

constant bool kHasTexture [[function_constant(kConstHasTexture)]];
constant uint kBlendMode [[function_constant(kConstBlendMode)]];
constant bool kDebugPredictedTint [[function_constant(kConstDebugPredictedTint)]];

constexpr sampler kLinearSampler(filter::linear, mip_filter::linear, address::clamp_to_edge);

// Pixel coverage of a ribbon whose borders lie at edge_dist == -1 and +1: one half for a pixel
// centred on a border. The geometry ends exactly there, so the outer half of the ramp is never
// drawn: a ribbon loses 0.25 px of width on average, and one thinner than a pixel leaves gaps
// where it passes between pixel centres. Only a wider strip from Rust can fix that.
static float ribbon_coverage(float edgeDist) {
    float perPixel = length(float2(dfdx(edgeDist), dfdy(edgeDist)));
    return saturate((1.0 - abs(edgeDist)) / max(perPixel, 1e-6) + 0.5);
}

// MARK: - Smart paper

// 0 = original, 1 = dark, 2 = dark highlighter. Specialization removes all colour
// math from regular drawing when the feature is off.
constant uint kPaperMode [[function_constant(kConstPaperMode)]];

static float3 paper_lab(float3 rgb) {
    float3 linearRGB = select(pow((rgb + 0.055) / 1.055, float3(2.4)),
                              rgb / 12.92, rgb <= 0.04045);
    float3 lms = float3(
        dot(linearRGB, float3(0.4122214708, 0.5363325363, 0.0514459929)),
        dot(linearRGB, float3(0.2119034982, 0.6806995451, 0.1073969566)),
        dot(linearRGB, float3(0.0883024619, 0.2817188376, 0.6299787005)));
    float3 roots = pow(lms, float3(1.0 / 3.0));
    return float3(
        dot(roots, float3(0.2104542553, 0.7936177850, -0.0040720468)),
        dot(roots, float3(1.9779984951, -2.4285922050, 0.4505937099)),
        dot(roots, float3(0.0259040371, 0.7827717662, -0.8086757660)));
}

static float3 paper_linear_rgb(float lightness, float2 ab) {
    float3 roots = lightness + float3(
        dot(ab, float2(0.3963377774, 0.2158037573)),
        dot(ab, float2(-0.1055613458, -0.0638541728)),
        dot(ab, float2(-0.0894841775, -1.2914855480)));
    float3 lms = roots * roots * roots;
    return float3(
        dot(lms, float3(4.0767416621, -3.3077115913, 0.2309699292)),
        dot(lms, float3(-1.2684380046, 2.6097574011, -0.3413193965)),
        dot(lms, float3(-0.0041960863, -0.7034186147, 1.7076147010)));
}

static bool paper_in_gamut(float3 rgb) {
    return all(rgb >= 0.0) && all(rgb <= 1.0);
}

static float3 paper_dark_rgb(float3 rgb) {
    // The built-in Black Fountain Pen uses #12161F, not literal RGB zero.
    if (all(rgb == 0.0) || all(abs(rgb * 255.0 - float3(18, 22, 31)) < 0.5)) {
        return float3(234, 236, 239) / 255.0;
    }
    if (all(rgb == 1.0)) return float3(20, 22, 26) / 255.0;
    float3 lab = paper_lab(rgb);
    float ramp = pow(saturate(1.0 - lab.x), 1.05);
    if (all(rgb == rgb.rrr)) {
        return mix(float3(20, 22, 26), float3(234, 236, 239), ramp) / 255.0;
    }
    float lightness = 0.20 + 0.74 * ramp;
    // A translucent marker must still brighten the paper under the writing.
    if (kPaperMode == 2u) lightness = max(lightness, lab.x);
    float2 ab = lab.yz * 1.08;
    float3 result = paper_linear_rgb(lightness, ab);
    if (!paper_in_gamut(result)) {
        // Reduce chroma along one ray, never clip R/G/B independently.
        float lo = 0.0, hi = 1.0;
        for (int i = 0; i < 8; ++i) {
            float mid = (lo + hi) * 0.5;
            if (paper_in_gamut(paper_linear_rgb(lightness, ab * mid))) lo = mid;
            else hi = mid;
        }
        result = paper_linear_rgb(lightness, ab * lo);
    }
    result = saturate(result);
    return select(1.055 * pow(result, float3(1.0 / 2.4)) - 0.055,
                  result * 12.92, result <= 0.0031308);
}

static half4 display_ink(half4 source) {
    if (kPaperMode == 0u || source.a <= 0.0h) return source;
    float alpha = float(source.a);
    float3 rgb = saturate(float3(source.rgb) / alpha);
    return half4(half3(paper_dark_rgb(rgb) * alpha), source.a);
}

// MARK: - Ribbons

struct RibbonOut {
    float4 position [[position]];
    half4 color;
    float edgeDist;
};

vertex RibbonOut vertex_stroke_ribbon(
    const device InkRibbonVertex* verts [[buffer(kBufVertices)]],
    constant FrameUniforms& uniforms [[buffer(kBufUniforms)]],
    uint vid [[vertex_id]])
{
    InkRibbonVertex v = verts[vid];
    RibbonOut out;
    out.position = uniforms.viewProjection * float4(float2(v.pos), 0.0, 1.0);
    out.color = unpack_unorm4x8_to_half(v.rgba_packed);
    out.edgeDist = v.edge_dist;
    return out;
}

vertex RibbonOut vertex_stroke_full(
    const device InkVertex* verts [[buffer(kBufVertices)]],
    constant FrameUniforms& uniforms [[buffer(kBufUniforms)]],
    uint vid [[vertex_id]])
{
    InkVertex v = verts[vid];
    RibbonOut out;
    out.position = uniforms.viewProjection * float4(float2(v.pos), 0.0, 1.0);
    out.color = half4(float4(v.color));
    out.edgeDist = v.edge_aa;
    return out;
}

// Dashes and dots arrive as separate geometry, so there is no pattern to apply here.
fragment half4 fragment_stroke_ribbon(RibbonOut in [[stage_in]]) {
    return display_ink(in.color) * half(ribbon_coverage(in.edgeDist));
}

// MARK: - Stamps

static half4 shade_stamp(half4 texel, half4 color, half opacity, uint slotAndSeed) {
    if ((slotAndSeed & INK_STAMP_MULTICOLOR_BIT) != 0u) {
        return display_ink(texel) * (color.a * opacity);
    }
    return display_ink(color) * (texel.a * opacity);
}

// Pixel coverage of an ellipse; `local` is 1 on its border. Uses the known radii: derivatives
// over a 2x2 block are too coarse for stamps of a few pixels. Exact distance for circles.
static float disc_coverage(float2 local, float2 radiusPx) {
    float r = max(length(local), 1e-3);
    float perPixel = max(length(local / radiusPx), 1e-3 / max(radiusPx.x, radiusPx.y)) / r;
    return saturate((1.0 - r) / perPixel + 0.5);
}

// Discs get half a pixel of extra geometry on every side for the outer half of their ramp.
// A texture must keep its exact size.
static float stamp_padding_px() {
    return kHasTexture ? 0.0 : 0.5;
}

struct PointStampOut {
    float4 position [[position]];
    float pointSize [[point_size]];
    float radiusPx [[flat]];
    float squarePerDisc [[flat]]; // Point square / disc, above 1 because of the padding
    half4 color [[flat]];
    half opacity [[flat]];
    float2 rotation [[flat]]; // (cos, sin)
    uint slotAndSeed [[flat]];
};

// One vertex per stamp, for round stamps up to 511 px. A rotated tip must be empty outside the
// circle inscribed in its texture: the point square does not grow to hold turned corners.
vertex PointStampOut vertex_point_stamp(
    const device StampInstance* stamps [[buffer(kBufVertices)]],
    constant FrameUniforms& uniforms [[buffer(kBufUniforms)]],
    uint vid [[vertex_id]])
{
    StampInstance s = stamps[vid];
    float diameter = 2.0 * max(s.size[0], s.size[1]) * uniforms.zoomScale;
    // Smaller points would hit or miss pixels at random; lower the opacity by the missing area.
    float visible = min(diameter * 0.5, 1.0);

    PointStampOut out;
    out.position = uniforms.viewProjection * float4(float2(s.center), 0.0, 1.0);
    diameter = clamp(diameter, 2.0f, INK_MAX_POINT_SIZE);
    out.radiusPx = diameter * 0.5;
    out.pointSize = min(diameter + 2.0 * stamp_padding_px(), INK_MAX_POINT_SIZE);
    out.squarePerDisc = out.pointSize / diameter;
    out.color = unpack_unorm4x8_to_half(s.rgba_packed);
    out.opacity = half(s.opacity * visible * visible);
    out.rotation = float2(cos(s.rotation_rad), sin(s.rotation_rad));
    out.slotAndSeed = s.texture_slot_and_seed;
    return out;
}

fragment half4 fragment_point_stamp(
    PointStampOut in [[stage_in]],
    texture2d<half> brushTex [[texture(kTexBrush), function_constant(kHasTexture)]],
    float2 pointCoord [[point_coord]])
{
    float2 local = pointCoord * 2.0 - 1.0;
    if (!kHasTexture) {
        half coverage = half(disc_coverage(local * in.squarePerDisc, float2(in.radiusPx)));
        return display_ink(in.color) * (coverage * in.opacity);
    }
    // Inverse of the rotation in vertex_instanced_stamp: from the page back to the tip.
    float2 turned = float2( local.x * in.rotation.x + local.y * in.rotation.y,
                           -local.x * in.rotation.y + local.y * in.rotation.x);
    half4 texel = brushTex.sample(kLinearSampler, turned * 0.5 + 0.5);
    return shade_stamp(texel, in.color, in.opacity, in.slotAndSeed);
}

struct InstancedStampOut {
    float4 position [[position]];
    float2 local; // [-1, 1] across the stamp, slightly more on a disc's padding
    float2 radiusPx [[flat]];
    half4 color [[flat]];
    half opacity [[flat]];
    uint slotAndSeed [[flat]];
};

// One four-vertex triangle strip per stamp, for any size and for different x and y radii.
vertex InstancedStampOut vertex_instanced_stamp(
    const device StampInstance* stamps [[buffer(kBufVertices)]],
    constant FrameUniforms& uniforms [[buffer(kBufUniforms)]],
    uint vid [[vertex_id]],
    uint iid [[instance_id]])
{
    StampInstance s = stamps[iid];
    float2 corner = float2(vid & 1u, vid >> 1u) * 2.0 - 1.0;
    float2 radii = max(float2(s.size), 1e-3); // Divided by below
    float2 padded = radii + stamp_padding_px() / max(uniforms.zoomScale, 1e-6);
    float2 scaled = corner * padded;
    float c = cos(s.rotation_rad);
    float n = sin(s.rotation_rad);
    float2 rotated = float2(scaled.x * c - scaled.y * n, scaled.x * n + scaled.y * c);

    InstancedStampOut out;
    out.position = uniforms.viewProjection * float4(float2(s.center) + rotated, 0.0, 1.0);
    out.local = corner * padded / radii;
    out.radiusPx = radii * uniforms.zoomScale;
    out.color = unpack_unorm4x8_to_half(s.rgba_packed);
    out.opacity = half(s.opacity);
    out.slotAndSeed = s.texture_slot_and_seed;
    return out;
}

fragment half4 fragment_instanced_stamp(
    InstancedStampOut in [[stage_in]],
    texture2d<half> brushTex [[texture(kTexBrush), function_constant(kHasTexture)]])
{
    if (!kHasTexture) {
        return display_ink(in.color) * (half(disc_coverage(in.local, in.radiusPx)) * in.opacity);
    }
    half4 texel = brushTex.sample(kLinearSampler, in.local * 0.5 + 0.5);
    return shade_stamp(texel, in.color, in.opacity, in.slotAndSeed);
}

// MARK: - Compositor

struct FullscreenOut {
    float4 position [[position]];
    float2 uv;
};

// One triangle that covers the screen, drawn with three vertices and no buffer.
vertex FullscreenOut vertex_fullscreen_triangle(uint vid [[vertex_id]]) {
    FullscreenOut out;
    out.uv = float2((vid << 1u) & 2u, vid & 2u);
    out.position = float4(out.uv.x * 2.0 - 1.0, 1.0 - out.uv.y * 2.0, 0.0, 1.0);
    return out;
}

// Optional bitmap tile input, display-encoded and premultiplied like ink. No pass
// is needed for vector pages. Apply only to paper/content, never photo attachments.
fragment half4 fragment_smart_dark_mode(
    FullscreenOut in [[stage_in]],
    texture2d<half> source [[texture(kTexBase)]],
    constant float& warmth [[buffer(kBufUniforms)]])
{
    half4 pixel = source.sample(kLinearSampler, in.uv);
    if (kPaperMode != 0u) return display_ink(pixel);
    if (warmth <= 0.0) return pixel;
    float3 tint = 1.0 - saturate(warmth) * float3(0, 1, 21) / 255.0;
    return half4(pixel.rgb * half3(tint), pixel.a);
}

// Puts the isolated active stroke on the finished ink in one pass. The formulas are the
// premultiplied forms of the separable blend modes, so they also hold on a transparent base.
fragment half4 fragment_dual_compositor(
    FullscreenOut in [[stage_in]],
    texture2d<half> texBase [[texture(kTexBase)]],
    texture2d<half> texActiveStroke [[texture(kTexActiveStroke)]],
    constant StrokeStyleUniforms& style [[buffer(kBufStyle)]])
{
    half4 base = texBase.sample(kLinearSampler, in.uv);
    if (is_null_texture(texActiveStroke)) {
        return base;
    }
    half4 stroke = texActiveStroke.sample(kLinearSampler, in.uv) * half(style.activeOpacity);

    if (kBlendMode == kCompositeErase) {
        return base * (1.0h - stroke.a);
    }
    half4 over = stroke + base * (1.0h - stroke.a);
    if (kBlendMode == kCompositeMultiply) {
        return half4(stroke.rgb * (1.0h - base.a) + base.rgb * (1.0h - stroke.a)
                         + stroke.rgb * base.rgb,
                     over.a);
    }
    if (kBlendMode == kCompositeScreen) {
        return half4(stroke.rgb + base.rgb - stroke.rgb * base.rgb, over.a);
    }
    return over;
}

// MARK: - Ephemeral overlay

// Predicted tail and laser trail, drawn above the page and never stored. The laser's fade over
// time is already in the vertex alpha.
fragment half4 fragment_ephemeral_overlay(
    RibbonOut in [[stage_in]],
    constant StrokeStyleUniforms& style [[buffer(kBufStyle)]])
{
    half coverage = half(ribbon_coverage(in.edgeDist));
    if (kDebugPredictedTint) {
        return half4(0.0h, 0.64h, 0.75h, 0.75h) * coverage;
    }
    if (style.laserCoreRatio <= 0.0) {
        return in.color * coverage;
    }

    // White-hot core inside a coloured glow that dies out towards the border.
    float d = abs(in.edgeDist);
    float perPixel = length(float2(dfdx(in.edgeDist), dfdy(in.edgeDist)));
    float softness = max(perPixel, 0.12);
    half core = half(1.0 - smoothstep(style.laserCoreRatio - softness,
                                      style.laserCoreRatio + softness, d));
    float outward = saturate((d - style.laserCoreRatio) / max(1.0 - style.laserCoreRatio, 1e-3));
    half4 glow = in.color * half(1.0 - outward * outward) * coverage;
    return mix(glow, half4(style.laserCoreColor) * in.color.a * coverage, core);
}
