/* Pinned 1.6.0 resident module. Only existing driver calls, no extra I/O
 * transactions. Product R + seven status-qualified bytes + four pad pairs.
 * Each sample is a UTF-16 private-use code unit. '-' means absent. */
.syntax unified
.cpu cortex-m3
.thumb
.text
.org 0x3e86
.Linit:
.org 0x419c
    bl .Lclear
.org 0x8fc2
.Lgpio:
.org 0x9a50
.Lwalk:
.org 0x15614
    bl .Lselect
.Lselret:
.org 0x15622
    bl .Lreceive
.Lrxret:
.org 0x19aee
    bl .Lexit
.Lwalkret:
.org 0x19b0c
    bl .Lone
.Loneret:
.org 0x19b2a
    bl .Ltwo
.Ltworet:
.org 0x1c97c
.Ltx:
.org 0x1cc28
.Lrx:

.org 0x22dfc
.Lselect:
    bl .Ltx
    str r0, [sp, #8]
    b.w .Lselret
.Lreceive:
    bl .Lrx
    ldr r1, [sp, #28]  /* caller LR saved by M0+155d6 */
    movw r2, #0x305
    cmp.w r2, r1, lsr #16
    bne .Ldone
    uxth r1, r1
    adr r2, .Lsites
    movs r3, #0
.Lfind:
    ldrh.w r12, [r2, r3]
    cmp r1, r12
    beq .Lfound
    adds r3, #2
    cmp r3, #14
    blo .Lfind
.Ldone:
    b.w .Lrxret
.Lfound:
    ldr r1, [sp, #8]
    orrs r1, r0
    ldrb r1, [r5]
    it ne
    movne.w r1, #256
    add.w r1, r1, #0xe000
    ldr r2, =0x03072f2c
    strh r1, [r2, r3]
    b .Ldone
.ltorg

.org 0x22ecc
.Lpads:
    ldr r1, =0x40170050
    ldr r2, [r1]
    ubfx r2, r2, #4, #1
    ldr r1, =0x50030050
    ldr r1, [r1]
    ubfx r1, r1, #2, #1
    add.w r2, r2, r1, lsl #1
    ldr r3, =0x03072f3a
    ldrb r1, [r3]
    add.w r2, r2, r1, lsl #2
    strb r2, [r3]
    bx lr
.Lexit:
    bl .Lpads
    bl .Lwalk
    bl .Lpads
    b.w .Lwalkret
.Lone:
    bl .Lgpio
    bl .Lpads
    b.w .Loneret
.ltorg

.org 0x22f28
    .byte 20,3,82,0
    .rept 8
    .short 45
    .endr
.Lsites:
    .short 0x3e9d,0x3ebb,0x3fed,0x3ff5,0x400f,0x4047,0x4083
.Ltwo:
    bl .Lgpio
    bl .Lpads
    movs r1, #0xe0
    strb r1, [r3, #1]
    b.w .Ltworet
.org 0x233b4
.Lclear:
    ldr r1, =0x03072f2c
    movs r2, #45
    movs r3, #14
.Lnext:
    strh r2, [r1, r3]
    subs r3, #2
    bpl .Lnext
    b.w .Linit
.ltorg
