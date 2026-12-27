#include "streaming/rendering/OpenGLYuvRenderer.h"

#include <QFile>
#include <QOpenGLContext>
#include <QOpenGLFunctions_3_3_Core>
#include <QOpenGLVersionFunctionsFactory>

OpenGLYuvRenderer::OpenGLYuvRenderer() = default;

OpenGLYuvRenderer::~OpenGLYuvRenderer()
{
    release();
}

static QByteArray loadGlsl(const char *path)
{
    QFile file(QString::fromLatin1(path));
    if (!file.open(QIODevice::ReadOnly)) return {};
    return file.readAll();
}

bool OpenGLYuvRenderer::initialize(QOpenGLFunctions_3_3_Core *gl, QString *error)
{
    const QByteArray vertexSource = loadGlsl(":/opennow/opengl330/opengl_yuv330.vert");
    const QByteArray fragmentSource = loadGlsl(":/opennow/opengl330/opengl_yuv330.frag");
    if (vertexSource.isEmpty() || fragmentSource.isEmpty()) {
        if (error) *error = QStringLiteral("OpenGL 3.3 YUV shaders are missing from resources");
        return false;
    }
    auto compile = [gl, error](GLenum type, const QByteArray &source) -> GLuint {
        const GLuint shader = gl->glCreateShader(type);
        const GLchar *data = source.constData();
        gl->glShaderSource(shader, 1, &data, nullptr);
        gl->glCompileShader(shader);
        GLint status = 0;
        gl->glGetShaderiv(shader, GL_COMPILE_STATUS, &status);
        if (status != GL_TRUE) {
            GLint length = 0;
            gl->glGetShaderiv(shader, GL_INFO_LOG_LENGTH, &length);
            QByteArray log(length, '\0');
            gl->glGetShaderInfoLog(shader, length, nullptr, log.data());
            if (error) *error = QString::fromUtf8(log);
            gl->glDeleteShader(shader);
            return 0;
        }
        return shader;
    };
    const GLuint vertex = compile(GL_VERTEX_SHADER, vertexSource);
    if (!vertex) return false;
    const GLuint fragment = compile(GL_FRAGMENT_SHADER, fragmentSource);
    if (!fragment) {
        gl->glDeleteShader(vertex);
        return false;
    }
    m_program = gl->glCreateProgram();
    gl->glAttachShader(m_program, vertex);
    gl->glAttachShader(m_program, fragment);
    gl->glLinkProgram(m_program);
    gl->glDeleteShader(vertex);
    gl->glDeleteShader(fragment);
    GLint status = 0;
    gl->glGetProgramiv(m_program, GL_LINK_STATUS, &status);
    if (status != GL_TRUE) {
        GLint length = 0;
        gl->glGetProgramiv(m_program, GL_INFO_LOG_LENGTH, &length);
        QByteArray log(length, '\0');
        gl->glGetProgramInfoLog(m_program, length, nullptr, log.data());
        if (error) *error = QString::fromUtf8(log);
        gl->glDeleteProgram(m_program);
        m_program = 0;
        return false;
    }
    gl->glUseProgram(m_program);
    gl->glUniform1i(gl->glGetUniformLocation(m_program, "u_luma"), 0);
    gl->glUniform1i(gl->glGetUniformLocation(m_program, "u_chroma"), 1);
    gl->glUniform1i(gl->glGetUniformLocation(m_program, "u_chroma2"), 2);
    gl->glUseProgram(0);
    gl->glGenVertexArrays(1, &m_vao);
    gl->glGenFramebuffers(1, &m_fbo);
    gl->glGenTextures(1, &m_output);
    m_gl = gl;
    m_initialized = true;
    return true;
}

bool OpenGLYuvRenderer::uploadPlane(QOpenGLFunctions_3_3_Core *gl, PlaneTexture &plane,
                                    GLint internalFormat, GLenum format,
                                    const OpenNowStreamerPlane &source,
                                    int width, int height, QString *error)
{
    if (!source.data || source.stride < uint32_t(width) || source.rows < uint32_t(height)) {
        if (error) *error = QStringLiteral("decoded plane is smaller than the frame dimensions");
        return false;
    }
    if (!plane.id) {
        gl->glGenTextures(1, &plane.id);
        gl->glBindTexture(GL_TEXTURE_2D, plane.id);
        gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
        gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
        gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
        gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
        gl->glTexImage2D(GL_TEXTURE_2D, 0, internalFormat, width, height, 0,
                         format, GL_UNSIGNED_BYTE, nullptr);
        plane.width = width;
        plane.height = height;
    }
    if (plane.width != width || plane.height != height) {
        gl->glDeleteTextures(1, &plane.id);
        plane.id = 0;
        return uploadPlane(gl, plane, internalFormat, format, source, width, height, error);
    }
    gl->glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
    gl->glPixelStorei(GL_UNPACK_ROW_LENGTH, GLint(source.stride));
    gl->glBindTexture(GL_TEXTURE_2D, plane.id);
    gl->glTexSubImage2D(GL_TEXTURE_2D, 0, 0, 0, width, height, format, GL_UNSIGNED_BYTE, source.data);
    gl->glPixelStorei(GL_UNPACK_ROW_LENGTH, 0);
    return true;
}

namespace {
struct GlStateGuard {
    QOpenGLFunctions_3_3_Core *gl;
    GLint unpackAlignment = 1;
    GLint unpackRowLength = 0;
    GLint activeTexture = GL_TEXTURE0;
    GLint viewport[4] = {0, 0, 0, 0};
    GLint textureBinding = 0;
    GLint program = 0;
    GLint framebuffer = 0;
    GLint vertexArray = 0;
    GLboolean depthTest = GL_FALSE;
    GLboolean blend = GL_FALSE;

    explicit GlStateGuard(QOpenGLFunctions_3_3_Core *functions) : gl(functions) {
        gl->glGetIntegerv(GL_UNPACK_ALIGNMENT, &unpackAlignment);
        gl->glGetIntegerv(GL_UNPACK_ROW_LENGTH, &unpackRowLength);
        gl->glGetIntegerv(GL_ACTIVE_TEXTURE, &activeTexture);
        gl->glGetIntegerv(GL_VIEWPORT, viewport);
        gl->glGetIntegerv(GL_TEXTURE_BINDING_2D, &textureBinding);
        gl->glGetIntegerv(GL_CURRENT_PROGRAM, &program);
        gl->glGetIntegerv(GL_FRAMEBUFFER_BINDING, &framebuffer);
        gl->glGetIntegerv(GL_VERTEX_ARRAY_BINDING, &vertexArray);
        depthTest = gl->glIsEnabled(GL_DEPTH_TEST);
        blend = gl->glIsEnabled(GL_BLEND);
    }

    ~GlStateGuard() {
        gl->glBindVertexArray(GLuint(vertexArray));
        gl->glUseProgram(GLuint(program));
        gl->glBindFramebuffer(GL_FRAMEBUFFER, GLuint(framebuffer));
        gl->glActiveTexture(GLenum(activeTexture));
        gl->glBindTexture(GL_TEXTURE_2D, GLuint(textureBinding));
        gl->glViewport(viewport[0], viewport[1], viewport[2], viewport[3]);
        gl->glPixelStorei(GL_UNPACK_ROW_LENGTH, unpackRowLength);
        gl->glPixelStorei(GL_UNPACK_ALIGNMENT, unpackAlignment);
        if (depthTest) gl->glEnable(GL_DEPTH_TEST); else gl->glDisable(GL_DEPTH_TEST);
        if (blend) gl->glEnable(GL_BLEND); else gl->glDisable(GL_BLEND);
    }
};
}

GLuint OpenGLYuvRenderer::render(const OpenNowStreamerVideoPlanes &planes, QString *error)
{
    auto *context = QOpenGLContext::currentContext();
    auto *gl = context ? QOpenGLVersionFunctionsFactory::get<QOpenGLFunctions_3_3_Core>(context) : nullptr;
    if (!gl) {
        if (error) *error = QStringLiteral("OpenGL 3.3 core context is unavailable");
        return 0;
    }
    if (!m_initialized && !initialize(gl, error)) return 0;
    GlStateGuard state(gl);
    if (planes.width == 0 || planes.height == 0
        || (planes.format != OPENNOW_STREAMER_PLANE_FORMAT_NV12
            && planes.format != OPENNOW_STREAMER_PLANE_FORMAT_YUV420P)) {
        if (error) *error = QStringLiteral("unsupported planar frame format");
        return 0;
    }
    const int width = int(planes.width);
    const int height = int(planes.height);
    const int chromaWidth = width / 2;
    const int chromaHeight = height / 2;
    if (chromaWidth <= 0 || chromaHeight <= 0) {
        if (error) *error = QStringLiteral("video dimensions must be even");
        return 0;
    }
    if (!uploadPlane(gl, m_luma, GL_R8, GL_RED, planes.planes[0], width, height, error)) return 0;
    if (planes.format == OPENNOW_STREAMER_PLANE_FORMAT_NV12) {
        if (!uploadPlane(gl, m_chroma, GL_RG8, GL_RG, planes.planes[1],
                         chromaWidth, chromaHeight, error)) return 0;
    } else {
        if (!uploadPlane(gl, m_chroma, GL_R8, GL_RED, planes.planes[1],
                         chromaWidth, chromaHeight, error)) return 0;
        if (!uploadPlane(gl, m_chroma2, GL_R8, GL_RED, planes.planes[2],
                         chromaWidth, chromaHeight, error)) return 0;
    }
    if (m_outputWidth != width || m_outputHeight != height) {
        gl->glBindTexture(GL_TEXTURE_2D, m_output);
        gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
        gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
        gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
        gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
        gl->glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, width, height, 0,
                         GL_RGBA, GL_UNSIGNED_BYTE, nullptr);
        m_outputWidth = width;
        m_outputHeight = height;
    }
    gl->glBindFramebuffer(GL_FRAMEBUFFER, m_fbo);
    gl->glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, m_output, 0);
    if (gl->glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE) {
        gl->glBindFramebuffer(GL_FRAMEBUFFER, 0);
        if (error) *error = QStringLiteral("OpenGL YUV conversion framebuffer is incomplete");
        return 0;
    }
    gl->glViewport(0, 0, width, height);
    gl->glDisable(GL_DEPTH_TEST);
    gl->glDisable(GL_BLEND);
    gl->glUseProgram(m_program);
    gl->glActiveTexture(GL_TEXTURE0);
    gl->glBindTexture(GL_TEXTURE_2D, m_luma.id);
    gl->glActiveTexture(GL_TEXTURE1);
    gl->glBindTexture(GL_TEXTURE_2D, m_chroma.id);
    gl->glActiveTexture(GL_TEXTURE2);
    gl->glBindTexture(GL_TEXTURE_2D, planes.format == OPENNOW_STREAMER_PLANE_FORMAT_NV12
        ? m_chroma.id : m_chroma2.id);
    gl->glUniform1i(gl->glGetUniformLocation(m_program, "u_format"),
                    int(planes.format));
    gl->glUniform1i(gl->glGetUniformLocation(m_program, "u_color_matrix"),
                    int(planes.color_matrix));
    gl->glUniform1i(gl->glGetUniformLocation(m_program, "u_full_range"),
                    planes.color_range == OPENNOW_STREAMER_COLOR_RANGE_FULL ? 1 : 0);
    gl->glUniform2f(gl->glGetUniformLocation(m_program, "u_chroma_offset"),
                    0.5f / float(width), 0.0f);
    gl->glBindVertexArray(m_vao);
    gl->glDrawArrays(GL_TRIANGLES, 0, 6);
    gl->glBindVertexArray(0);
    gl->glUseProgram(0);
    gl->glBindFramebuffer(GL_FRAMEBUFFER, 0);
    if (!m_reported) {
        m_reported = true;
        qInfo("OpenGL 3.3 YUV renderer active: #version 330 shader, GL_R8/GL_RG8 planar upload, "
              "GL_UNPACK_ALIGNMENT=1, GL_UNPACK_ROW_LENGTH=%u, format=%u, matrix=%u, range=%u",
              planes.planes[0].stride, planes.format, planes.color_matrix, planes.color_range);
    }
    return m_output;
}

void OpenGLYuvRenderer::release()
{
    if (!m_gl || !QOpenGLContext::currentContext()) return;
    auto *gl = m_gl;
    auto reset = [gl](PlaneTexture &plane) {
        if (plane.id) gl->glDeleteTextures(1, &plane.id);
        plane = {};
    };
    reset(m_luma);
    reset(m_chroma);
    reset(m_chroma2);
    if (m_output) gl->glDeleteTextures(1, &m_output);
    if (m_fbo) gl->glDeleteFramebuffers(1, &m_fbo);
    if (m_vao) gl->glDeleteVertexArrays(1, &m_vao);
    if (m_program) gl->glDeleteProgram(m_program);
    m_output = 0;
    m_fbo = 0;
    m_vao = 0;
    m_program = 0;
    m_outputWidth = 0;
    m_outputHeight = 0;
    m_initialized = false;
    m_gl = nullptr;
}
