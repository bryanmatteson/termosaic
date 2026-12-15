// Timing rules shared by the live Metal host and its deterministic tests.
#pragma once
#include <math.h>

static const double period = 1.0 / 120.0;

typedef enum { Missing, Skipped, Early, OnTime, Late } Interval;

static inline Interval classify(double previous, double presented, double gpuEnd) {
    if (!isfinite(previous) || !isfinite(presented) || !isfinite(gpuEnd) ||
        !(previous>0 && gpuEnd>0)) return Missing;
    // Called only after the presented handler has fired. A zero time means
    // the drawable was skipped. Preserve the last actual presentation.
    if (presented==0) return Skipped;
    if (presented<=previous || presented<gpuEnd) return Missing;
    // A 120 Hz ProMotion panel can step by half a period. Place the
    // thresholds halfway to the adjacent slots so 12.499 ms fails too.
    double delta = presented-previous;
    if (delta<0.75*period) return Early;
    if (delta>1.25*period) return Late;
    return OnTime;
}

typedef struct {
    double last;
    unsigned intervals, early, late, invalid, skipped;
    unsigned pendingSkips, longestSkipRun, gapsAfterSkips, readyBeforePrevious;
} Cadence;

// A burst of skipped drawables and the following long interval describe
// overlapping losses. Keep the counts separate, including trailing skips.
static inline void observe(Cadence *c, double presented, double gpuEnd) {
    switch (classify(c->last,presented,gpuEnd)) {
        case Missing:
            c->invalid++;
            return;
        case Skipped:
            c->skipped++;
            if (++c->pendingSkips > c->longestSkipRun) c->longestSkipRun=c->pendingSkips;
            return;
        case Late:
            c->late++;
            if (c->pendingSkips) c->gapsAfterSkips++;
            if (gpuEnd<=c->last) c->readyBeforePrevious++;
            break;
        case Early: c->early++; break;
        case OnTime: break;
    }
    c->pendingSkips=0;
    c->intervals++;
    c->last=presented;
}
