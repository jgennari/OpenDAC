#ifndef SIGNAL_OVERLAY_H
#define SIGNAL_OVERLAY_H

#include <stdint.h>

#define SIGNAL_OVERLAY_BASE UINT32_C(0x03018000)
#define SIGNAL_OVERLAY_CAPACITY UINT32_C(16384)
#define SIGNAL_OVERLAY_MAGIC UINT32_C(0x31474953)
#define SIGNAL_OVERLAY_VERSION UINT32_C(1)
#define SIGNAL_OVERLAY_FRAMES 480
#define SIGNAL_OVERLAY_PAUSE UINT32_C(1)
#define SIGNAL_OVERLAY_STOP UINT32_C(2)
#define SIGNAL_OVERLAY_DRAIN UINT32_C(0x10000)
#define SIGNAL_OVERLAY_BAD_REQUEST UINT32_C(0xffffffff)
#define SIGNAL_OVERLAY_BAD_STORAGE UINT32_C(0xfffffffe)
#define SIGNAL_OVERLAY_BAD_STATE UINT32_C(0xfffffffd)

enum signal_overlay_family {
    SIGNAL_OVERLAY_SUSTAINED = 1,
    SIGNAL_OVERLAY_FINITE = 2,
};

enum signal_overlay_id {
    SIGNAL_OVERLAY_SINE = 1,
    SIGNAL_OVERLAY_SQUARE = 2,
    SIGNAL_OVERLAY_TRIANGLE = 3,
    SIGNAL_OVERLAY_SAW = 4,
    SIGNAL_OVERLAY_LEFT = 5,
    SIGNAL_OVERLAY_RIGHT = 6,
    SIGNAL_OVERLAY_IN_PHASE = 7,
    SIGNAL_OVERLAY_ANTI_PHASE = 8,
    SIGNAL_OVERLAY_WHITE = 9,
    SIGNAL_OVERLAY_PINK = 10,
    SIGNAL_OVERLAY_BROWN = 11,
    SIGNAL_OVERLAY_LINEAR = 12,
    SIGNAL_OVERLAY_LOG = 13,
    SIGNAL_OVERLAY_BENCH = 14,
};

struct signal_overlay_image {
    uint32_t magic;
    uint32_t abi_version;
    uint32_t family;
    uint32_t image_bytes;
    uint32_t init_offset;
    uint32_t render_offset;
    uint32_t state_bytes;
    uint32_t state_align;
};

struct signal_overlay_request {
    uint32_t id;
    uint32_t hz;
    uint32_t flags;
    uint32_t service_context;
};

typedef uint32_t signal_overlay_block[SIGNAL_OVERLAY_FRAMES][2];
typedef void (*signal_overlay_service)(uint32_t context);
typedef uint32_t (*signal_overlay_init)(
    void *state, uint32_t state_bytes, uint32_t id, uint32_t hz);
typedef uint32_t (*signal_overlay_render)(
    void *state, const struct signal_overlay_request *request,
    signal_overlay_block *out, signal_overlay_service service);

_Static_assert(sizeof(struct signal_overlay_image) == 32, "overlay descriptor size");
_Static_assert(sizeof(struct signal_overlay_request) == 16, "overlay request size");
_Static_assert(sizeof(signal_overlay_block) == 3840, "overlay PCM block size");

#endif
