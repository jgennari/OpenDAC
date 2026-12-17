/* Unicorn fixture only. Offsets relative to M0, not a firmware image.
 * Copy only the call sites and the probe body into the emulated mapping.
 * No evidence that these scratch addresses are available on board.
 */
.syntax unified
.cpu cortex-m3
.thumb
.text
.org 0x155bc
    bl .Lwrite
.org 0x15614
    bl .Lselector
.org 0x15622
    bl .Lread
.org 0x1c97c
.Ltx:
.org 0x1cc28
.Lrx:
.org 0x27000

/* Keep the caller's SP intact for the fifth driver argument. After the
 * driver returns, pack the 24-bit register and one byte into arg0.
 * A failed read may expose stale data. Always inspect arg1 (status).
 */
.macro capture driver, site
    bl \driver
    push {r0-r4, lr}
    mov r4, r0
    ldr r3, [sp, #28]
    rev r3, r3
    bic.w r3, r3, #255
.if \site == 0x155bc
    ldrb r2, [sp, #32]
    orr.w r3, r3, r2
.elseif \site == 0x15622
    ldrb r2, [r5]
    orr.w r3, r3, r2
.endif
    ldr r0, =0x03040000
    ldr r1, =0x03041000
    ldr r1, [r1]
    ldr r2, =\site
    bl .Lappend
    pop.w {r0-r4, lr}
    ldr lr, =(0x03050000 + \site + 5)
    bx lr
.endm
.Lwrite:
    capture .Ltx, 0x155bc
.Lselector:
    capture .Ltx, 0x15614
.Lread:
    capture .Lrx, 0x15622
.ltorg
.Lappend:
#include "recorder.S"
