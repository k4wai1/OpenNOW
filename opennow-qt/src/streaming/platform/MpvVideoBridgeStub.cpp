#include "MpvVideoBridge.h"

#if !defined(Q_OS_LINUX)
MpvVideoBridge::MpvVideoBridge(QObject *parent)
    : QObject(parent)
{
}

bool MpvVideoBridge::isActive()
{
    return false;
}

void MpvVideoBridge::publishHostWindow(quintptr)
{
}

void MpvVideoBridge::setCaptureActive(bool, quintptr)
{
}

void MpvVideoBridge::setOverlayActive(bool)
{
}
#endif
