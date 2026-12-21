/* Stock 1.6.0 M0-relative fragments. No stack allocation or new peripheral writes.
 * Redirect only the two calls and reuse the tails of three diagnostic strings.
 * ET followed by first failure count, pre/post pad pairs, final failure count,
 * and cached core MHz (three decimal digits). */
.syntax unified
.cpu cortex-m3
.thumb
.text
.org 0x3e86
.Linit:
.org 0x4174
    bl .Lfirst
.org 0x419c
    bl .Lsecond
.org 0x15518
.Lwrite:

.macro pads
    ldr r1, =0x40170050
    ldr r2, [r1]
    ubfx r2, r2, #4, #1
    ldr r1, =0x50030050
    ldr r1, [r1]
    ubfx r1, r1, #2, #1
    add.w r2, r2, r1, lsl #1
    adds r2, #48
.endm

.org 0x22dfc
.Lfirst:
    bl .Lwrite
    ldr r3, =0x03072f28
    ldr r1, =0x0300426e
    ldrb r1, [r1]
    adds r1, #48
    strb r1, [r3, #6]
    pads
    strb r2, [r3, #8]
    ldr lr, =0x03054179
    bx lr
.ltorg
.org 0x22ecc
.Lsecond:
    pads
    ldr r3, =0x03072f28
    strb r2, [r3, #10]
    bl .Linit
    ldr r3, =0x03072f28
    ldr r1, =0x0300426e
    ldrb r1, [r1]
    adds r1, #48
    strb r1, [r3, #12]
    ldr lr, =0x030541a1
    ldr r1, =0x03007cd8
    b .Lclock
.ltorg
.org 0x22f28
    .byte 20,3,69,0,84,0,45,0,45,0,45,0,45,0,45,0,45,0,45,0
.Lclock:
    add.w r12, r3, #12
    ldr r1, [r1]
    ldr r2, =1000000
    udiv r1, r1, r2
    adds r3, #18
    movs r2, #10
.Ldigit:
    udiv r0, r1, r2
    mls r1, r0, r2, r1
    adds r1, #48
    strb r1, [r3]
    mov r1, r0
    subs r3, #2
    cmp r3, r12
    bne .Ldigit
    bx lr
.ltorg
