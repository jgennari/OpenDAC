.syntax unified
.thumb

.macro peq_block bits
    .section .text.opendac_peq_block_\bits,"ax",%progbits
    .p2align 2
    .global opendac_peq_block_\bits
    .type opendac_peq_block_\bits,%function
    .thumb_func
opendac_peq_block_\bits:
    // AAPCS args: delay (two little-endian i64s), coefficients, first
    // channel sample, and frame count (nonzero).
    push {r4-r11, lr}
    push {r0}
    mov lr, r3
    ldm r1, {r7-r11}            // b0, b1, b2, f1, f2
    ldm r0, {r3-r6}             // first lo/hi, second lo/hi
    adds.w r3, r3, #(1 << (\bits - 1))
    adc r4, r4, #0
    movs r0, #0                 // stage clip count

.Lsample\@:
    ldr r1, [r2]
    smlal r3, r4, r7, r1        // rounded accumulator (first already includes bias)
    cmp.w r4, #(1 << (\bits - 3))
    bge .Lpositive\@
    cmn.w r4, #(1 << (\bits - 3))
    ble .Lnegative\@
.Lin_range\@:
    lsr.w r12, r3, #\bits
    orr.w r12, r12, r4, lsl #(32 - \bits)
    bfc r3, #\bits, #(32 - \bits)
.Lupdate\@:
    str.w r12, [r2], #8
    // The low bits of the rounded accumulator equal fraction + bias.
    // Carry that bias into the next first delay along with the fraction.
    adds r3, r3, r5
    adc r4, r6, #0
    smlal r3, r4, r8, r1
    smlal r3, r4, r10, r12
    smull r5, r6, r9, r1
    smlal r5, r6, r11, r12
    subs.w lr, lr, #1
    bne .Lsample\@

    subs.w r3, r3, #(1 << (\bits - 1))
    sbc r4, r4, #0
    pop {r1}
    stm r1, {r3-r6}
    pop {r4-r11, pc}

.Lnegative\@:
    // At exactly the lowest high word, the low word can bring the
    // rounded result back inside the symmetric +/- (2^29 - 1) rails.
    blt .Lnegative_clip\@
    cmp.w r3, #(1 << \bits)
    bhs .Lin_range\@
.Lnegative_clip\@:
    mov.w r12, #(1 << 29)
    rsb.w r12, r12, #1
    b .Lclipped\@
.Lpositive\@:
    mov.w r12, #(1 << 29)
    sub.w r12, r12, #1
.Lclipped\@:
    adds r0, #1
    mov.w r3, #(1 << (\bits - 1)) // zero fraction, retain the rounding bias
    b .Lupdate\@
    .size opendac_peq_block_\bits, .-opendac_peq_block_\bits
.endm

peq_block 28
peq_block 29
peq_block 30
