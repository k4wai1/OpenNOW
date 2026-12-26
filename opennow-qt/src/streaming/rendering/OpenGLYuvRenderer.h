#pragma once

#include "opennow_streamer_ffi.h"

#include <QtGui/qopengl.h>
#include <QString>
#include <cstdint>

class QOpenGLFunctions_3_3_Core;

class OpenGLYuvRenderer
{
public:
    OpenGLYuvRenderer();
    ~OpenGLYuvRenderer();

    GLuint render(const OpenNowStreamerVideoPlanes &planes, QString *error);
    void release();

    bool initialized() const { return m_initialized; }

private:
    struct PlaneTexture {
        GLuint id = 0;
        int width = 0;
        int height = 0;
    };

    bool initialize(QOpenGLFunctions_3_3_Core *gl, QString *error);
    bool uploadPlane(QOpenGLFunctions_3_3_Core *gl, PlaneTexture &plane,
                     GLint internalFormat, GLenum format,
                     const OpenNowStreamerPlane &source, int width, int height,
                     QString *error);

    QOpenGLFunctions_3_3_Core *m_gl = nullptr;
    bool m_initialized = false;
    bool m_reported = false;
    GLuint m_program = 0;
    GLuint m_vao = 0;
    GLuint m_fbo = 0;
    GLuint m_output = 0;
    int m_outputWidth = 0;
    int m_outputHeight = 0;
    PlaneTexture m_luma;
    PlaneTexture m_chroma;
    PlaneTexture m_chroma2;
};
