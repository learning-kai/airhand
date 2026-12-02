// Clean-Room MIT HLSL shader: Linear scRGB (BT.709, 1.0 = 80 nits) -> BT.2020 ST.2084 PQ Limited-Range P010.
// Supports arbitrary output scaling and clockwise rotation (0 / 90 / 180 / 270 deg) directly on GPU.

Texture2D<float4> srcTex : register(t0);
SamplerState linearSamp : register(s0);

cbuffer Params : register(b0) {
    float2 invOutSize;
    uint rotationDeg;
    float _pad;
};

struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VSOut vertex(uint id : SV_VertexID) {
    VSOut o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    o.uv = uv;
    return o;
}

float2 rotate_uv(float2 uv) {
    // Map rotated output UV back to unrotated desktop source UV.
    if (rotationDeg == 90) {
        return float2(uv.y, 1.0 - uv.x);
    } else if (rotationDeg == 180) {
        return float2(1.0 - uv.x, 1.0 - uv.y);
    } else if (rotationDeg == 270) {
        return float2(1.0 - uv.y, uv.x);
    }
    return uv;
}

float3 scrgb_to_bt2020_pq(float3 scrgb) {
    float3 rgb709 = max(scrgb, 0.0);
    // ITU-R BT.709 -> BT.2020 linear primaries conversion matrix
    float3 rgb2020 = float3(
        0.6274039 * rgb709.r + 0.3292830 * rgb709.g + 0.0433131 * rgb709.b,
        0.0690973 * rgb709.r + 0.9195404 * rgb709.g + 0.0113623 * rgb709.b,
        0.0163914 * rgb709.r + 0.0880133 * rgb709.g + 0.8955953 * rgb709.b
    );
    // scRGB 1.0 = 80 nits; SMPTE ST.2084 normalizes peak luminance to 10,000 nits.
    float3 L = saturate(rgb2020 * (80.0 / 10000.0));
    const float m1 = 0.1593017578125;
    const float m2 = 78.84375;
    const float c1 = 0.8359375;
    const float c2 = 18.8515625;
    const float c3 = 18.6875;
    float3 Lm = pow(L, m1);
    return pow((c1 + c2 * Lm) / (1.0 + c3 * Lm), m2);
}

// Pass 1: Full-resolution 10-bit limited-range Y plane -> DXGI_FORMAT_R16_UNORM RTV of P010
float ps_y(VSOut i) : SV_Target {
    float2 uv = rotate_uv(i.uv);
    float3 pq = scrgb_to_bt2020_pq(srcTex.SampleLevel(linearSamp, uv, 0).rgb);
    float y = 0.2627 * pq.r + 0.6780 * pq.g + 0.0593 * pq.b;
    float y10 = floor(clamp(64.0 + 876.0 * y, 64.0, 940.0) + 0.5);
    return y10 * (64.0 / 65535.0);
}

// Pass 2: Half-resolution 10-bit limited-range UV plane -> DXGI_FORMAT_R16G16_UNORM RTV of P010
float2 ps_uv(VSOut i) : SV_Target {
    float2 uv = rotate_uv(i.uv);
    float3 pq = scrgb_to_bt2020_pq(srcTex.SampleLevel(linearSamp, uv, 0).rgb);
    float y = 0.2627 * pq.r + 0.6780 * pq.g + 0.0593 * pq.b;
    float cb = (pq.b - y) / 1.8814;
    float cr = (pq.r - y) / 1.4746;
    float cb10 = floor(clamp(512.0 + 896.0 * cb, 64.0, 960.0) + 0.5);
    float cr10 = floor(clamp(512.0 + 896.0 * cr, 64.0, 960.0) + 0.5);
    return float2(cb10, cr10) * (64.0 / 65535.0);
}
