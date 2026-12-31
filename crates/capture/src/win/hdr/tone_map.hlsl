// Turns an HDR picture into a normal one, on the graphics card.

Texture2D<float4> picture : register(t0);

cbuffer Settings : register(b0)
{
    // Makes the white of normal programs 1.
    float scale;
};

// One triangle that covers the whole picture. Its corners go clockwise, because
// the graphics card skips triangles that it sees from behind.
float4 corners(uint number : SV_VertexID) : SV_Position
{
    return float4(number == 2 ? 3 : -1, number == 1 ? 3 : -1, 0, 1);
}

float4 tone_map(float4 position : SV_Position) : SV_Target
{
    // Colours that a normal screen cannot show are below zero here.
    float3 colour = max(picture.Load(int3(position.xy, 0)).rgb * scale, 0);

    // Most of the picture stays as it is. Only what is brighter than this is
    // squeezed into the room that is left, instead of all becoming white.
    const float keep = 0.8;
    const float room = 1 - keep;
    float brightest = max(colour.r, max(colour.g, colour.b));
    if (brightest > keep)
    {
        float over = brightest - keep;
        colour *= (keep + room * over / (over + room)) / brightest;
    }

    // HDR pictures count light. Normal ones use the sRGB curve.
    float3 dark = colour * 12.92;
    float3 light = 1.055 * pow(max(colour, 0.0001), 1 / 2.4) - 0.055;
    return float4(colour <= 0.0031308 ? dark : light, 1);
}
