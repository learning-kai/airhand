// Clean-room scRGB (linear FP16, 1.0 = 80 nits) -> Rec.2020 + SMPTE ST.2084 (PQ) 10-bit shader.

cbuffer HdrParams : register(b0)
{
    float sdrWhiteScale;
    float maxNits;
    float2 _pad;
};

Texture2D<float4> srcTex : register(t0);
SamplerState srcSamp : register(s0);

struct VsOut
{
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VsOut vs_main(uint vid : SV_VertexID)
{
    VsOut o;
    float2 p = float2((vid << 1) & 2, vid & 2);
    o.pos = float4(p * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    o.uv = p;
    return o;
}

// Rec.709 (scRGB) -> Rec.2020 linear primary matrix
static const float3x3 REC709_TO_REC2020 = float3x3(
    0.627404, 0.329283, 0.043313,
    0.069097, 0.919540, 0.011362,
    0.016391, 0.088013, 0.895595
);

float3 linear_to_pq(float3 nits_norm)
{
    const float m1 = 0.1593017578125;
    const float m2 = 78.84375;
    const float c1 = 0.8359375;
    const float c2 = 18.8515625;
    const float c3 = 18.6875;

    float3 ym = pow(saturate(nits_norm), m1);
    return pow((c1 + c2 * ym) / (1.0 + c3 * ym), m2);
}

float4 ps_main(VsOut i) : SV_TARGET
{
    float3 scrgb = srcTex.Sample(srcSamp, i.uv).rgb;
    // scRGB 1.0 = 80 nits; clamp negative out-of-gamut values and normalize to 10,000 nits PQ peak
    float3 linear709 = max(scrgb, 0.0) * 80.0;
    float3 linear2020 = max(mul(REC709_TO_REC2020, linear709), 0.0);
    float3 pq = linear_to_pq(linear2020 / 10000.0);
    return float4(pq, 1.0);
}
