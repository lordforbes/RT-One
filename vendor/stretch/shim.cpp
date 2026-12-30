// Interface C de Signalsmith Stretch pour src/stretch.rs : échantillons entrelacés.
#include "signalsmith-stretch.h"

using Engine = signalsmith::stretch::SignalsmithStretch<float>;

struct RtStretch {
    Engine engine;
    int channels;
};

struct View {
    float *data;
    int channels;
    struct Channel {
        float *data;
        int step;
        float &operator[](int i) const { return data[long(i) * step]; }
    };
    Channel operator[](int c) const { return {data + c, channels}; }
};

extern "C" {
RtStretch *rt_stretch_new(int channels, float rate) {
    auto *h = new RtStretch{Engine(), channels};
    h->engine.presetDefault(channels, rate);
    return h;
}
void rt_stretch_free(RtStretch *h) { delete h; }
int rt_stretch_input_latency(RtStretch *h) { return h->engine.inputLatency(); }
int rt_stretch_output_latency(RtStretch *h) { return h->engine.outputLatency(); }
void rt_stretch_seek(RtStretch *h, float *in, int frames, double speed) {
    h->engine.reset();
    h->engine.seek(View{in, h->channels}, frames, speed);
}
void rt_stretch_process(RtStretch *h, float *in, int in_frames, float *out, int out_frames) {
    h->engine.process(View{in, h->channels}, in_frames, View{out, h->channels}, out_frames);
}
}
