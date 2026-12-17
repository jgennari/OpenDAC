/* M0 offsets except the final M33 call. Use DWT cycles, leaving SysTick untouched.
 * Mark timing invalid on wrap, clock-cache change or DAC write errors. */
.syntax unified
.cpu cortex-m3
.thumb
.text
.equ desc, 0x03072f28
.equ timer, 0xe0001000
.equ demcr, 0xe000edfc
.equ saved, 0x03051b78
.equ errors, 0x0300426e
.equ hz, 0x03007cd8

.org 0x1648
.Ltwo:
    bl .Lgpio
    ldr r3, =desc
    ldrh r2, [r3,#4]
    cmp r2, #45
    beq 1f
    adds r3, #12
    bl .Lstamp
1:  ldr pc, =0x03083419
.ltorg

.org 0x1670
.Lone:
    bl .Lgpio
    ldr r3, =desc
    ldrh r2, [r3,#4]
    cmp r2, #45
    beq .Lback
    ldrh r0, [r3,#18]
    cmp r0, #45
    bne .Lback
    adds r3, #16
    bl .Lstamp
    b.w .Lfinish
.Lback:
    ldr pc, =0x03069b11
.ltorg

.org 0x16a0
.Lstamp:
    ldr r0, =timer
    ldr r0, [r0,#4]
    ldr r1, =desc
    ldr r1, [r1,#20]
    subs r0, r1
    ubfx r1, r0, #0, #12
    ubfx r0, r0, #12, #12
    add.w r1, r1, #0x4000
    add.w r0, r0, #0x4000
    strh r1, [r3]
    strh r0, [r3,#2]
    bx lr
.ltorg

.org 0x1b54
.Lmeasure:
    ldr r2, =hz
    ldr r2, [r2]
    ldr r3, =1000000
    udiv r2, r2, r3
    add.w r2, r2, #0x4000
    bx lr
.ltorg

#ifdef ACTIVE
.org 0x1bf4
.Lselector:
    bl .Ltx
    str r0, [sp,#8]
    b.w .Lselret
.org 0x20cc
.Lreceive:
    bl .Lrx
    ldr r1, [sp,#8]
    orrs r1, r0
    beq 1f
    ldr r1, =desc+6
    subs r1, r5, r1
    cmp r1, #2
    bhi 1f
    movs r1, #0x41
    strb r1, [r5,#1]
1:  b.w .Lrxret
.ltorg
.org 0x20f0
.Lstatus:
    ldr r2, =errors
    ldrb r2, [r2]
    cmp r2, #2
    bhs 1f
    mov.w r2, #0x4000
    strh r2, [r1]
    mov.w r0, #0xf0000
    b.w .Lread
1:  bx lr
.ltorg
#endif

.org 0x2884
.Lenable:
    ldr r2, =demcr
    ldr r3, [r2]
    orr r3, #0x01000000
    str r3, [r2]
    dsb
    isb
    b .Lenable2
.ltorg
.org 0x28b0
.Lenable2:
    ldr r2, =timer
    ldr r3, [r2]
    ldr r2, =saved
    str r3, [r2,#4]
    ldr r2, =timer
    orr r3, #1
    str r3, [r2]
    b.w .Lwrite
.ltorg
.org 0x3e64
    bl .Lsave
.org 0x3e6c
    bl .Lstart
.Lstarted:
.org 0x3e76
    bl .Llast
.Llastret:
.org 0x63b0
.Lsave:
    ldr r2, =demcr
    ldr r3, [r2]
    ldr r2, =saved
    str r3, [r2]
    b.w .Lenable
.ltorg
.org 0x6488
.Lrestore:
    ldr r2, =saved
    ldr r3, [r2,#4]
    str r3, [r0]
    ldr r3, [r2]
    ldr r2, =demcr
    str r3, [r2]
    bx lr
.ltorg
.org 0x8fc2
.Lgpio:
.org 0x15518
.Lwrite:
.org 0x155d6
.Lread:
#ifdef ACTIVE
.org 0x15614
    bl .Lselector
.Lselret:
.org 0x15622
    bl .Lreceive
.Lrxret:
#endif
.org 0x19b0c
    bl .Lone
.org 0x1c97c
.Ltx:
.org 0x1cc28
.Lrx:

.org 0x22dfc
.Lstart:
#ifdef ACTIVE
    ldr r1, =desc+6
    bl .Lstatus
    movs r1, #16
    lsls r0, r1, #13
#endif
    bl .Lwrite
    ldr r1, =timer
    ldr r2, [r1,#4]
    ldr r3, =desc
    str r2, [r3,#20]
    bl .Lmeasure
    ldr r3, =desc
    strh r2, [r3,#4]
1:  b.w .Lstarted
.ltorg

.org 0x22ecc
.Lfinish:
    ldr r0, =timer
    ldr r1, [r0,#4]
    ldr r3, =desc
    ldr r2, [r3,#20]
    subs r1, r2
    bl .Lrestore
    bl .Lmeasure
    ldr r3, =desc
    ldrh r0, [r3,#4]
    cmp r0, r2
    it ne
    orrne r0, #0x800
    tst r1, #0xff000000
    it ne
    orrne r0, #0x400
    ldr r2, =errors
    ldrb r2, [r2]
    orr.w r0, r0, r2, lsl #8
    strh r0, [r3,#4]
    b.w .Lback
.ltorg

.org 0x22f28
.Lproduct:
#ifdef ACTIVE
    .byte 20,3,80,0
#else
    .byte 20,3,84,0
#endif
    .rept 8
    .short 45
    .endr
    .word 0
.Llast:
    bl .Lwrite
#ifdef ACTIVE
    adr.w r1, .Lproduct+8
    bl .Lstatus
#endif
    adr.w r3, .Lproduct
    b.w .Ltail
.org 0x23394
.Ltail:
    ldr r1, =timer
    ldr r0, [r1,#4]
    ldr r1, [r3,#20]
    subs r0, r1
    ubfx r0, r0, #6, #14
    add.w r0, r0, #0x4000
    strh r0, [r3,#10]
    b.w .Llastret
.ltorg

.org 0x33414
    bl .Ltwo
