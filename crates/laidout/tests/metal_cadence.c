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
    assert(classify(start,0,start-0.01)==Missing);
    assert(classify(0,next,start)==Missing);
    assert(classify(start,next,next+0.001)==Missing);
    assert(classify(start,next,NAN)==Missing);
    assert(classify(start,INFINITY,start)==Missing);
}
