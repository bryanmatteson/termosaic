// Timing rules shared by the live Metal host and its deterministic tests.
#pragma once
#include <math.h>

static const double period = 1.0 / 120.0;

typedef enum { Missing, Early, OnTime, Late } Interval;

static inline Interval classify(double previous, double presented, double gpuEnd) {
    if (!isfinite(previous) || !isfinite(presented) || !isfinite(gpuEnd) ||
        !(previous>0 && gpuEnd>0 && presented>previous && presented>=gpuEnd)) return Missing;
    // A 120 Hz ProMotion panel can step by half a period. Place the
    // thresholds halfway to the adjacent slots so 12.499 ms fails too.
    double delta = presented-previous;
    if (delta<0.75*period) return Early;
    if (delta>1.25*period) return Late;
    return OnTime;
}
