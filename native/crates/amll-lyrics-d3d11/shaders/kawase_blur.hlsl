// Dual Kawase blur passes for continuous depth-of-field lyric blur and glow bloom.
// Compiled at runtime via D3DCompile (d3dcompiler_47.dll ships with Windows).

cbuffer BlurParams : register(b0) {
    float2 texel_size;
    float offset;
    float _pad;
};

Texture2D src_tex : register(t0);
SamplerState linear_clamp : register(s0);

struct VsOut {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VsOut vs_fullscreen(uint id : SV_VertexID) {
    VsOut o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.uv = uv;
    o.pos = float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    return o;
}

float4 ps_kawase_down(VsOut i) : SV_TARGET {
    float2 hp = texel_size * (0.5 + offset);
    float4 sum = src_tex.Sample(linear_clamp, i.uv) * 4.0;
    sum += src_tex.Sample(linear_clamp, i.uv - hp);
    sum += src_tex.Sample(linear_clamp, i.uv + hp);
    sum += src_tex.Sample(linear_clamp, i.uv + float2(hp.x, -hp.y));
    sum += src_tex.Sample(linear_clamp, i.uv + float2(-hp.x, hp.y));
    return sum * 0.125;
}

float4 ps_kawase_up(VsOut i) : SV_TARGET {
    float2 hp = texel_size * (0.5 + offset);
    float4 sum = 0.0;
    sum += src_tex.Sample(linear_clamp, i.uv + float2(-hp.x * 2.0, 0.0));
    sum += src_tex.Sample(linear_clamp, i.uv + float2(-hp.x, hp.y)) * 2.0;
    sum += src_tex.Sample(linear_clamp, i.uv + float2(0.0, hp.y * 2.0));
    sum += src_tex.Sample(linear_clamp, i.uv + float2(hp.x, hp.y)) * 2.0;
    sum += src_tex.Sample(linear_clamp, i.uv + float2(hp.x * 2.0, 0.0));
    sum += src_tex.Sample(linear_clamp, i.uv + float2(hp.x, -hp.y)) * 2.0;
    sum += src_tex.Sample(linear_clamp, i.uv + float2(0.0, -hp.y * 2.0));
    sum += src_tex.Sample(linear_clamp, i.uv + float2(-hp.x, -hp.y)) * 2.0;
    return sum / 12.0;
}
