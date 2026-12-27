#pragma once

#include <QObject>
#include <QtGlobal>

class MpvVideoBridge : public QObject
{
    Q_OBJECT
public:
    explicit MpvVideoBridge(QObject *parent = nullptr);

    static bool isActive();
    static void publishHostWindow(quintptr windowId);
    static void setCaptureActive(bool active, quintptr windowId);
    Q_INVOKABLE void setOverlayActive(bool active);
};
