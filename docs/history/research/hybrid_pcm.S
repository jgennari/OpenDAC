/* Offline overlay fragments at M0-relative offsets in the pinned stock RX. */
.syntax unified
.cpu cortex-m3
.thumb
.text

/* Direct 24/32-bit input into the same replacement as 16-bit input. */
.org 0x194f2
    beq.n .Ldirect_setup
.org 0x194f6
    beq.n .Ldirect_setup
.org 0x194fc
.Ldirect_setup:

/* r0 = destination, r2 = descending word index.
 * Stock saves r4/r5 and owns the loop tail, count update and return.
 */
.org 0x19506
    adr.n r4, .Lwave
    ubfx r5, r2, #1, #5
    ldrsb r5, [r4, r5]
    lsls r5, r5, #17
    str.w r5, [r0, r2, lsl #2]
    nop

/* Retired direct 24-bit conversion. Frame i is round(127*sin(2*pi*i/32)).
 * Each adjacent pair of destination words shares the same frame index.
 */
.org 0x19520
.Lwave:
    .byte 0, 25, 49, 71, 90, 106, 117, 125
    .byte 127, 125, 117, 106, 90, 71, 49, 25
    .byte 0, -25, -49, -71, -90, -106, -117, -125
    .byte -127, -125, -117, -106, -90, -71, -49, -25

/* Inline 24/32-bit arms join the 16-bit arm. Keep the width predicates,
 * empty-buffer branch, and common count update.
 */
.org 0x198d4
    beq.n .Linline_setup
.org 0x198d8
.Linline_setup:
.org 0x198e2
    adr.w r2, .Lwave
.Linline_loop:
    ubfx r3, r0, #1, #5
    ldrsb r3, [r2, r3]
    lsls r3, r3, #17
    str.w r3, [r1, r0, lsl #2]
    subs r0, r0, #1
    bpl.n .Linline_loop
    ldr.w r2, .Lcount_pointer
    b.n .Linline_count
.org 0x1990e
.Linline_count:
.org 0x19c08
.Lcount_pointer: /* Existing stock literal, not copied from this object. */
