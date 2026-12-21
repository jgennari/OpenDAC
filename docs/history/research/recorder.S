/* Cortex-M3 Thumb-2 leaf. Call with BL or BLX.
 * r0 = buffer, r1 = tick, r2 = event ID, r3 = arg0, r4 = arg1.
 * All GPRs, SP, LR, and APSR.NZCVQ are preserved. No return value.
 * Requires 12 bytes on the calling stack, separate from the buffer.
 *
 * Buffer is little-endian, 4-byte aligned, and 12 + 16 * capacity bytes.
 * Header words at +0, +4, +8 are capacity, count, and dropped.
 * Set capacity to the number of allocated slots and zero both counters.
 * Records begin at +12 and contain tick, event ID, arg0, arg1 (u32 each).
 * At capacity, retain existing records and increment dropped, saturating
 * at UINT32_MAX. The caller serializes writers to each buffer, including
 * interrupt contexts, and takes snapshots while its writer is quiescent.
 */

.syntax unified
.cpu cortex-m3
.thumb
.text
.balign 2
.global recorder_append
.type recorder_append, %function
.thumb_func
recorder_append:
    push    {r5-r7}
    mrs     r5, apsr
    ldr     r6, [r0, #4]
    ldr     r7, [r0]
    cmp     r6, r7
    bhs     .Ldrop

    add.w   r7, r0, r6, lsl #4
    str     r1, [r7, #12]
    str     r2, [r7, #16]
    str     r3, [r7, #20]
    str     r4, [r7, #24]
    dmb     sy
    adds    r6, #1
    str     r6, [r0, #4]
    b       .Lreturn

.Ldrop:
    ldr     r6, [r0, #8]
    adds    r6, #1
    beq     .Lreturn
    str     r6, [r0, #8]

.Lreturn:
    msr     APSR_nzcvq, r5
    pop     {r5-r7}
    bx      lr
.size recorder_append, . - recorder_append
