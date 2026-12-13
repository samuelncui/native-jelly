/* PROBE ONLY (fork branch probe-gst-pipeline, not for upstream): can the app reach the GStreamer
 * pipeline LG's libpf builds for StarfishMediaAPIs, without any private layout? The executable
 * exports gst_pipeline_new (Makefile: --export-dynamic-symbol), so libpf's call binds here and is
 * forwarded with RTLD_NEXT. The last pipeline libpf made is then logged every 2 s for 40 s: its
 * state, clock type, base time and the clock's time. */
#include <dlfcn.h>
#include <pthread.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

extern FILE *elogf;

typedef void *(*fn_pipeline_new)(const char *);
typedef void *(*fn_get_clock)(void *);
typedef unsigned long long (*fn_get_u64)(void *);
typedef int (*fn_get_state)(void *, int *, int *, unsigned long long);
typedef const char *(*fn_type_name)(void *);
typedef void (*fn_unref)(void *);

static void *volatile g_sf_pipeline;
static pthread_once_t g_watch_once = PTHREAD_ONCE_INIT;

static void *watch(void *arg) {
    (void)arg;
    fn_get_clock get_clock = (fn_get_clock)dlsym(RTLD_DEFAULT, "gst_element_get_clock");
    fn_get_u64 base_time = (fn_get_u64)dlsym(RTLD_DEFAULT, "gst_element_get_base_time");
    fn_get_u64 clock_time = (fn_get_u64)dlsym(RTLD_DEFAULT, "gst_clock_get_time");
    fn_get_state get_state = (fn_get_state)dlsym(RTLD_DEFAULT, "gst_element_get_state");
    fn_type_name type_name = (fn_type_name)dlsym(RTLD_DEFAULT, "g_type_name_from_instance");
    fn_unref unref = (fn_unref)dlsym(RTLD_DEFAULT, "gst_object_unref");
    for (int i = 0; i < 20; i++) {
        sleep(2);
        void *p = g_sf_pipeline;
        if (!p || !get_clock || !base_time || !clock_time || !get_state || !type_name || !unref)
            continue;
        int cur = -1, pending = -1;
        get_state(p, &cur, &pending, 0);
        void *clock = get_clock(p);
        unsigned long long bt = base_time(p);
        unsigned long long now = clock ? clock_time(clock) : 0;
        if (elogf) {
            fprintf(elogf, "gstprobe: pipeline=%p state=%d pending=%d clock=%s base=%llu now=%llu running=%lld\n",
                    p, cur, pending, clock ? type_name(clock) : "(none)", bt, now,
                    clock ? (long long)(now - bt) : -1LL);
            fflush(elogf);
        }
        if (clock)
            unref(clock);
    }
    return NULL;
}

static void start_watch(void) {
    pthread_t t;
    if (pthread_create(&t, NULL, watch, NULL) == 0)
        pthread_detach(t);
}

void *gst_pipeline_new(const char *name) {
    static fn_pipeline_new real;
    if (!real)
        real = (fn_pipeline_new)dlsym(RTLD_NEXT, "gst_pipeline_new");
    void *p = real ? real(name) : NULL;
    Dl_info caller;
    memset(&caller, 0, sizeof caller);
    dladdr(__builtin_return_address(0), &caller);
    if (elogf) {
        fprintf(elogf, "gstprobe: gst_pipeline_new(\"%s\") = %p from %s (real=%p)\n",
                name ? name : "(null)", p, caller.dli_fname ? caller.dli_fname : "?", (void *)real);
        fflush(elogf);
    }
    if (p && caller.dli_fname && strstr(caller.dli_fname, "libpf")) {
        g_sf_pipeline = p;
        pthread_once(&g_watch_once, start_watch);
    }
    return p;
}
