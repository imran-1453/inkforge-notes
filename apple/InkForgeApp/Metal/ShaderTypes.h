// Binding indices and memory layouts shared by the Metal shaders.
//
// Included by Shaders.metal only: Swift cannot import this header without a bridging header, so
// PipelineLibrary.swift mirrors the values and ShaderRenderTests proves both sides match.

#ifndef INKFORGE_SHADER_TYPES_H
#define INKFORGE_SHADER_TYPES_H

#include <metal_stdlib>
using namespace metal;

enum InkBufferIndex {
    kBufVertices = 0, // InkRibbonVertex[], InkVertex[] or StampInstance[]
    kBufUniforms = 1, // FrameUniforms
    kBufStyle = 2,    // StrokeStyleUniforms
};

enum InkTextureIndex {
    kTexBase = 0,  // Compositor: finished ink of the page
    kTexBrush = 0, // Stamps: brush tip
    kTexActiveStroke = 1,
};

enum InkFunctionConstantIndex {
    kConstHasTexture = 0,
    kConstBlendMode = 1,
    kConstDebugPredictedTint = 2,
};

enum InkCompositeMode {
    kCompositeSourceOver = 0,
    kCompositeMultiply = 1,
    kCompositeErase = 2,
    kCompositeScreen = 3,
};

// StampInstance::texture_slot_and_seed: the tip texture carries its own colours.
#define INK_STAMP_MULTICOLOR_BIT 0x8000u

// Largest [[point_size]] Apple GPUs rasterize.
#define INK_MAX_POINT_SIZE 511.0f

struct FrameUniforms {
    float4x4 viewProjection; // Page points, y down -> clip space
    float2 viewportSizePx;
    float zoomScale;         // Drawable pixels per page point
    float timeSec;
};

struct StrokeStyleUniforms {
    float activeOpacity;  // Extra opacity of the whole active stroke, normally 1
    float laserCoreRatio; // Hot core radius / stroke radius; 0 draws a plain stroke
    float2 reserved;
    float4 laserCoreColor; // Premultiplied
};

// The three structs below mirror crates/ink-contracts byte for byte. The packed types matter:
// a plain float4 would align to 16 bytes and move InkVertex::color from offset 24 to 32.
struct InkRibbonVertex {
    packed_float2 pos;
    uint rgba_packed; // Premultiplied, display-encoded, red lowest; includes a pen's opacity
    float edge_dist;  // Exactly -1 or +1 on the two borders of the stroke
    float arc_length;
    uint flags;
};

struct InkVertex {
    packed_float2 pos;
    packed_float2 normal;
    packed_float2 uv;
    // Premultiplied, display-encoded. Known Rust bug: brush opacity is missing here unless the
    // stroke is a pattern or laser brush (see StrokeStyleUniforms in PipelineLibrary.swift).
    packed_float4 color;
    float width;
    float arc_length;
    float edge_aa; // Same meaning as InkRibbonVertex::edge_dist
    uint brush_flags;
};

struct StampInstance {
    packed_float2 center;
    packed_float2 size; // Radii, in page points
    float rotation_rad; // Clockwise on the y-down page
    float opacity;
    uint rgba_packed;
    uint texture_slot_and_seed;
};

static_assert(sizeof(FrameUniforms) == 80, "FrameUniforms must be 80 bytes");
static_assert(sizeof(StrokeStyleUniforms) == 32, "StrokeStyleUniforms must be 32 bytes");
static_assert(sizeof(InkRibbonVertex) == 24, "InkRibbonVertex must be 24 bytes");
static_assert(sizeof(InkVertex) == 56, "InkVertex must be 56 bytes");
static_assert(sizeof(StampInstance) == 32, "StampInstance must be 32 bytes");

#endif
