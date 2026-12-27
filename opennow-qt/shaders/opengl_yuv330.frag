#version 330 core
in vec2 v_uv;
out vec4 frag_color;

uniform sampler2D u_luma;
uniform sampler2D u_chroma;
uniform sampler2D u_chroma2;
uniform int u_format;
uniform int u_color_matrix;
uniform int u_full_range;
uniform vec2 u_chroma_offset;

void main()
{
    vec2 source = clamp(v_uv, vec2(0.0), vec2(1.0));
    float y = texture(u_luma, source).r;
    vec2 uv = clamp(source + u_chroma_offset, vec2(0.0), vec2(1.0));
    float u;
    float v;
    if (u_format == 1) {
        vec2 interleaved = texture(u_chroma, uv).rg;
        u = interleaved.r - 0.5;
        v = interleaved.g - 0.5;
    } else {
        u = texture(u_chroma, uv).r - 0.5;
        v = texture(u_chroma2, uv).r - 0.5;
    }
    if (u_full_range == 0) {
        y = max(0.0, y - 16.0 / 255.0) * (255.0 / 219.0);
        u *= 255.0 / 224.0;
        v *= 255.0 / 224.0;
    }
    vec3 rgb;
    if (u_color_matrix == 1) {
        rgb = vec3(y + 1.402 * v, y - 0.344136 * u - 0.714136 * v, y + 1.772 * u);
    } else if (u_color_matrix == 3) {
        rgb = vec3(y + 1.4746 * v, y - 0.164553 * u - 0.571353 * v, y + 1.8814 * u);
    } else {
        rgb = vec3(y + 1.5748 * v, y - 0.187324 * u - 0.468124 * v, y + 1.8556 * u);
    }
    frag_color = vec4(clamp(rgb, 0.0, 1.0), 1.0);
}
