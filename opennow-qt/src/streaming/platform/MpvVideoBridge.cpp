#include "MpvVideoBridge.h"

#include <QDir>
#include <QFile>
#include <QLoggingCategory>

#include <X11/Xatom.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#undef Bool
#undef None
#undef Status
#undef True
#undef False

#include <mutex>

Q_LOGGING_CATEGORY(lcMpvBridge, "opennow.mpv")

namespace {

std::mutex g_mutex;
Display *g_display = nullptr;
quintptr g_hostWindow = 0;
quintptr g_mpvWindow = 0;
Cursor g_blankCursor = 0;

Display *display()
{
    if (!g_display)
        g_display = XOpenDisplay(nullptr);
    return g_display;
}

QString runtimePath(const QString &suffix)
{
    const QString runtimeDir = QString::fromLocal8Bit(qgetenv("XDG_RUNTIME_DIR"));
    if (runtimeDir.isEmpty())
        return {};
    const QString pid = QString::fromLocal8Bit(qgetenv("OPENNOW_APP_PID"));
    const QString name = (!pid.isEmpty() && pid.toULongLong() > 0)
        ? QStringLiteral("opennow-%1-%2").arg(suffix, pid)
        : QStringLiteral("opennow-%1").arg(suffix);
    return QDir(runtimeDir).filePath(name);
}

quint32 mpvPid()
{
    QStringList paths{runtimePath(QStringLiteral("mpv-pid"))};
    const QString runtimeDir = QString::fromLocal8Bit(qgetenv("XDG_RUNTIME_DIR"));
    if (!runtimeDir.isEmpty())
        paths.append(QDir(runtimeDir).filePath(QStringLiteral("opennow-mpv-pid")));
    for (const QString &path : paths) {
        QFile file(path);
        if (!file.open(QIODevice::ReadOnly))
            continue;
        bool ok = false;
        const quint32 pid = file.readAll().trimmed().toUInt(&ok);
        if (ok)
            return pid;
    }
    return 0;
}

quintptr findMpvChild(Display *dpy, quintptr parent, quint32 pid)
{
    if (!dpy || !parent || !pid)
        return 0;
    Window root = 0;
    Window *children = nullptr;
    unsigned int count = 0;
    if (!XQueryTree(dpy, static_cast<Window>(parent), &root, &root, &children, &count))
        return 0;
    quintptr found = 0;
    quintptr lastChild = 0;
    const Atom netWmPid = XInternAtom(dpy, "_NET_WM_PID", 1);
    for (unsigned int i = 0; i < count; ++i) {
        lastChild = static_cast<quintptr>(children[i]);
        if (netWmPid != 0) {
            Atom type = 0;
            int format = 0;
            unsigned long items = 0;
            unsigned long remaining = 0;
            unsigned char *data = nullptr;
            if (XGetWindowProperty(dpy, children[i], netWmPid, 0, 1, 0, XA_CARDINAL,
                                   &type, &format, &items, &remaining, &data) == Success
                && format == 32 && items >= 1 && data) {
                const auto childPid = *reinterpret_cast<unsigned long *>(data);
                if (childPid == pid)
                    found = static_cast<quintptr>(children[i]);
            }
            if (data)
                XFree(data);
        }
        if (found)
            break;
        char *windowName = nullptr;
        if (XFetchName(dpy, children[i], &windowName) == Success && windowName) {
            const QString title = QString::fromLocal8Bit(windowName);
            if (title.contains(QStringLiteral("OpenNOW Video"), Qt::CaseInsensitive))
                found = static_cast<quintptr>(children[i]);
            XFree(windowName);
        }
        if (found)
            break;
    }
    if (!found && count == 1)
        found = lastChild;
    if (children)
        XFree(children);
    return found;
}

Cursor blankCursor(Display *dpy)
{
    if (g_blankCursor != 0)
        return g_blankCursor;
    const Window root = DefaultRootWindow(dpy);
    Pixmap pixmap = XCreatePixmap(dpy, root, 1, 1, 1);
    XColor color{};
    g_blankCursor = XCreatePixmapCursor(dpy, pixmap, pixmap, &color, &color, 0, 0);
    XFreePixmap(dpy, pixmap);
    return g_blankCursor;
}

} // namespace

MpvVideoBridge::MpvVideoBridge(QObject *parent)
    : QObject(parent)
{
}

bool MpvVideoBridge::isActive()
{
    return qEnvironmentVariable("OPENNOW_VIDEO_BACKEND").trimmed()
        .compare(QStringLiteral("mpv"), Qt::CaseInsensitive) == 0;
}

void MpvVideoBridge::publishHostWindow(quintptr windowId)
{
    if (!isActive() || !windowId)
        return;
    std::lock_guard<std::mutex> lock(g_mutex);
    const bool windowChanged = g_hostWindow != windowId;
    g_hostWindow = windowId;
    const QString runtimeDir = QString::fromLocal8Bit(qgetenv("XDG_RUNTIME_DIR"));
    if (runtimeDir.isEmpty())
        return;
    if (windowChanged) {
        QFile::remove(QDir(runtimeDir).filePath(QStringLiteral("opennow-mpv-pid")));
        QFile::remove(runtimePath(QStringLiteral("mpv-pid")));
    }
    const QString path = runtimePath(QStringLiteral("mpv-wid"));
    if (path.isEmpty())
        return;
    QFile file(path);
    if (file.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
        file.write(QByteArray::number(static_cast<unsigned long long>(windowId)));
        file.flush();
    }
    const QString sharedPath = QDir(runtimeDir).filePath(QStringLiteral("opennow-mpv-wid"));
    QFile shared(sharedPath);
    if (shared.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
        shared.write(QByteArray::number(static_cast<unsigned long long>(windowId)));
        shared.flush();
    }
}

void MpvVideoBridge::setCaptureActive(bool active, quintptr windowId)
{
    if (!isActive() || !windowId)
        return;
    std::lock_guard<std::mutex> lock(g_mutex);
    Display *dpy = display();
    if (!dpy)
        return;
    const Window window = static_cast<Window>(windowId);
    XSync(dpy, 0);
    if (active) {
        const int pointer = XGrabPointer(dpy, window, 0,
                     ButtonPressMask | ButtonReleaseMask | PointerMotionMask
                         | ButtonMotionMask | EnterWindowMask | LeaveWindowMask,
                     GrabModeAsync, GrabModeAsync, window, blankCursor(dpy), CurrentTime);
        const int keyboard = XGrabKeyboard(dpy, window, 0, GrabModeAsync, GrabModeAsync, CurrentTime);
        XSetInputFocus(dpy, window, RevertToParent, CurrentTime);
        if (pointer != GrabSuccess || keyboard != GrabSuccess) {
            qCWarning(lcMpvBridge) << "X11 grab failed" << pointer << keyboard;
        }
        Window root = 0;
        int x = 0;
        int y = 0;
        unsigned int width = 0;
        unsigned int height = 0;
        unsigned int border = 0;
        unsigned int depth = 0;
        if (pointer == GrabSuccess
            && XGetGeometry(dpy, window, &root, &x, &y, &width, &height, &border, &depth)) {
            XWarpPointer(dpy, 0, window, 0, 0, 0, 0,
                         static_cast<int>(width / 2), static_cast<int>(height / 2));
        }
    } else {
        XUngrabPointer(dpy, CurrentTime);
        XUngrabKeyboard(dpy, CurrentTime);
        XDefineCursor(dpy, window, 0);
    }
    XSync(dpy, 0);
}

void MpvVideoBridge::setOverlayActive(bool active)
{
    if (!isActive())
        return;
    std::lock_guard<std::mutex> lock(g_mutex);
    Display *dpy = display();
    if (!dpy)
        return;
    const quint32 pid = mpvPid();
    const quintptr child = findMpvChild(dpy, g_hostWindow, pid);
    if (child) {
        g_mpvWindow = child;
        if (active)
            XUnmapWindow(dpy, static_cast<Window>(child));
        else
            XMapRaised(dpy, static_cast<Window>(child));
        XSync(dpy, 0);
        qCDebug(lcMpvBridge) << "mpv child window" << child << "overlay" << active;
    }
}
