#pragma once

#include <QObject>
#include <QtGlobal>

class MpvVideoBridge : public QObject
{
    Q_OBJECT
    Q_PROPERTY(bool active READ active CONSTANT)
public:
    explicit MpvVideoBridge(QObject *parent = nullptr);

    bool active() const { return isActive(); }
    static bool isActive();
    static void publishHostWindow(quintptr windowId);
    static void setCaptureActive(bool active, quintptr windowId);
    Q_INVOKABLE void setOverlayActive(bool active);
};
