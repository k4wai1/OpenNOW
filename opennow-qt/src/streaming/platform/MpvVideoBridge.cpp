#include <X11/Xlib.h>
#include <X11/Xutil.h>

#include "MpvVideoBridge.h"

#include <QCoreApplication>
#include <QCryptographicHash>
#include <QDir>
#include <QFile>
#include <QGuiApplication>
#include <QLoggingCategory>

#include <cstdio>
#include <mutex>
#include <unistd.h>

Q_LOGGING_CATEGORY(lcMpvBridge, "opennow.mpv")

namespace {

std::mutex g_mutex;
Display *g_display = nullptr;
quintptr g_hostWindow = 0;
quintptr g_mpvWindow = 0;
Cursor g_blankCursor = None;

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
    QFile file(runtimePath(QStringLiteral("mpv-pid")));
    if (!file.open(QIODevice::ReadOnly))
        return 0;
    bool ok = false;
    const quint32 pid = file.readAll().trimmed().toUInt(&ok);
    return ok ? pid : 0;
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
    const Atom netWmPid = XInternAtom(dpy, "_NET_WM_PID", True);
    for (unsigned int i = 0; i < count; ++i) {
        lastChild = static_cast<quintptr>(children[i]);
        if (netWmPid != None) {
            Atom type = None;
            int format = 0;
            unsigned long items = 0;
            unsigned long remaining = 0;
            unsigned char *data = nullptr;
            if (XGetWindowProperty(dpy, children[i], netWmPid, 0, 1, False, XA_CARDINAL,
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
        char *windowClass = nullptr;
        if (XFetchName(dpy, children[i], &windowClass) == Success && windowClass) {
            const QString title = QString::fromLocal8Bit(windowClass);
            if (title.contains(QStringLiteral("OpenNOW Video"), Qt::CaseInsensitive))
                found = static_cast<quintptr>(children[i]);
            XFree(windowClass);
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
    if (g_blankCursor != None)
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
    g_hostWindow = windowId;
    const QString path = runtimePath(QStringLiteral("mpv-wid"));
    if (path.isEmpty())
        return;
    QFile file(path);
    if (file.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
        file.write(QByteArray::number(static_cast<unsigned long long>(windowId)));
        file.flush();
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
    if (active) {
        XGrabPointer(dpy, window, False,
                     ButtonPressMask | ButtonReleaseMask | PointerMotionMask
                         | ButtonMotionMask | EnterWindowMask | LeaveWindowMask,
                     GrabModeAsync, GrabModeAsync, window, blankCursor(dpy), CurrentTime);
        XGrabKeyboard(dpy, window, False, GrabModeAsync, GrabModeAsync, CurrentTime);
        XSetInputFocus(dpy, window, RevertToParent, CurrentTime);
        Window root = 0;
        int x = 0;
        int y = 0;
        unsigned int width = 0;
        unsigned int height = 0;
        unsigned int border = 0;
        unsigned int depth = 0;
        if (XGetGeometry(dpy, window, &root, &x, &y, &width, &height, &border, &depth)) {
            XWarpPointer(dpy, None, window, 0, 0, 0, 0,
                         static_cast<int>(width / 2), static_cast<int>(height / 2));
        }
    } else {
        XUngrabPointer(dpy, CurrentTime);
        XUngrabKeyboard(dpy, CurrentTime);
        XDefineCursor(dpy, window, None);
    }
    XSync(dpy, False);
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
        XSync(dpy, False);
        qCDebug(lcMpvBridge) << "mpv child window" << child << "overlay" << active;
    }
}
