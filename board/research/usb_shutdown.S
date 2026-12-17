/* M0 1.6.0. First falling latch write per audio pin after initial codec
 * startup. All GPIO stores still execute once with their original operands. */
.syntax unified
.cpu cortex-m3
.thumb
.text
.org 0x3e64
    bl .Lpower
.org 0x3e86
.Linit:
.org 0x419c
    bl .Larm
.org 0x8fde
    b.w .Lstore
.org 0x9a50
.Lwalk:
.org 0x15518
.Lwrite:
.org 0x19aee
    bl .Lusb

.org 0x22dfc
.Lstore:
    str r1, [r0]
    bic.w r3, r2, r1
    cmp r3, #16
    beq .Lbank1
    cmp r3, #4
    bne .Lret
    ldr r3, =0x50030000
    cmp r0, r3
    bne .Lret
    movs r3, #6
    b .Lmatch
.Lbank1:
    ldr r3, =0x40170000
    cmp r0, r3
    bne .Lret
    movs r3, #0
.Lmatch:
    push {r0-r2, r4}
    ldr r4, =0x03072f2c
    ldrb r0, [r4, #13]
    cbz r0, .Lpop
    ldrh r0, [r4, r3]
    cmp r0, #45
    beq .Lrecord
.Lpop:
    pop {r0-r2, r4}
.Lret:
    movs r3, #1
    bx lr
.ltorg

.org 0x22ecc
.Lrecord:
    /* Other slot's low byte can also be 45. Use its high byte. */
    rsb.w r0, r3, #7
    ldrb r0, [r4, r0]
    cmp r0, #0
    ite eq
    moveq r2, #4
    movne r2, #0
    adds r3, r4, r3
    ubfx r0, lr, #0, #10
    add.w r0, r0, #0xe000
    strh r0, [r3]
    ubfx r0, lr, #10, #10
    add.w r0, r0, #0xe000
    strh r0, [r3, #2]
    ldrb r0, [r4, #12]
    cbz r0, .Lnowalk
    adds r2, #8
.Lnowalk:
    ldrb r0, [r4, #14]
    cbz r0, .Lnopower
    adds r2, #16
.Lnopower:
    ldr r0, =0x0300426e
    ldrb r0, [r0]
    add.w r2, r2, r0, lsl #5
    b .Lpads
.ltorg

.org 0x22f28
    .byte 20,3,83,0
    .rept 8
    .short 45
    .endr
.Lpads:
    ldr r0, =0x40170050
    ldr r0, [r0]
    ubfx r0, r0, #4, #1
    adds r2, r0
    ldr r0, =0x50030050
    ldr r0, [r0]
    ubfx r0, r0, #2, #1
    add.w r2, r2, r0, lsl #1
    add.w r2, r2, #0xe000
    strh r2, [r3, #4]
    b .Lpop
.ltorg

.org 0x23394
.Lpower:
    ldr r2, =0x03072f3a
    ldrb r3, [r2, #1]
    cbz r3, .Lskip
    ldrb r3, [r2]
    cmp r3, #255
    itt lo
    addlo r3, #1
    strblo r3, [r2]
.Lskip:
    b.w .Lwrite
.ltorg

.org 0x233b4
.Larm:
    ldr r1, =0x03072f38
    ldrb r2, [r1, #1]
    cbnz r2, .Larmed
    mov.w r2, #0xe000
    strh r2, [r1]
    strh r2, [r1, #2]
.Larmed:
    b.w .Linit
.ltorg

.org 0x23758
.Lusb:
    ldr r2, =0x03072f38
    ldrb r3, [r2, #1]
    cbz r3, .Lskipusb
    ldrb r3, [r2]
    cmp r3, #255
    itt lo
    addlo r3, #1
    strblo r3, [r2]
.Lskipusb:
    b.w .Lwalk
.ltorg
