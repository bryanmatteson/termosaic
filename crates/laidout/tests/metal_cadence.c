#include "../examples/metal/cadence.h"
#include <assert.h>

int main(void) {
    double start=310000, next=start+period;
    assert(classify(start,next,start-0.01)==OnTime);
    assert(classify(start,next+0.000005,next)==OnTime);
    assert(classify(start,next-0.000005,start)==OnTime);
    assert(classify(start,start+0.012499,start-0.01)==Late);
    assert(classify(start,start+0.016666,start+0.002)==Late);
    assert(classify(start,start+0.004167,start)==Early);
    assert(classify(start,start,start-0.01)==Missing);
    assert(classify(start,start-period,start-0.01)==Missing);
    assert(classify(start,0,start-0.01)==Skipped);
    assert(classify(0,next,start)==Missing);
    assert(classify(start,next,next+0.001)==Missing);
    assert(classify(start,next,NAN)==Missing);
    assert(classify(start,INFINITY,start)==Missing);

    // Observed three-drawable discard. The first new presentation is
    // 33.333 ms after the previous one, despite timely GPU completion.
    Cadence c={.last=start};
    observe(&c,0,start-0.015273875);
    observe(&c,0,start-0.006852042);
    observe(&c,0,start+0.001733250);
    assert(c.last==start && !c.intervals && c.skipped==3 && c.longestSkipRun==3);
    observe(&c,start+0.033333,start+0.009826958);
    assert(c.intervals==1 && c.late==1 && c.gapsAfterSkips==1 && !c.pendingSkips);
    assert(!c.readyBeforePrevious && !c.invalid);
    observe(&c,c.last+period,c.last-0.004);
    observe(&c,c.last+2*period,c.last-0.014);
    assert(c.intervals==3 && c.late==2 && c.gapsAfterSkips==1 && c.readyBeforePrevious==1);
    double anchor=c.last;
    observe(&c,NAN,anchor);
    observe(&c,anchor,anchor);
    observe(&c,0,anchor);
    assert(c.last==anchor && c.invalid==2 && c.skipped==4 && c.longestSkipRun==3);
    assert(c.pendingSkips==1 && c.intervals==3);
}
