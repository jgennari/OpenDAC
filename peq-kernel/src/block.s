.syntax unified
.thumb

.macro peq_sample bits, offset, block
    ldr r1, [r2, #\offset]
    smlal r3, r4, r7, r1        // rounded accumulator (first already includes bias)
    // High words in [-2^(bits-4), 2^(bits-4)) guarantee an
    // in-range result. A shift tests all the upper bits at once.
    add.w r0, r4, #(1 << (\bits - 4))
    lsrs r0, #(\bits - 3)
    bne .Lcheck\block\()_\offset
.Lin_range\block\()_\offset:
    lsrs r0, r3, #\bits
    orr.w r0, r0, r4, lsl #(32 - \bits)
    bfc r3, #\bits, #(32 - \bits)
.Lupdate\block\()_\offset:
    str r0, [r2, #\offset]
    // Carry fraction + rounding bias into the next first delay.
    adds r3, r3, r5
    adc r4, r6, #0
    smlal r3, r4, r8, r1
    smlal r3, r4, r10, r0
    smull r5, r6, r9, r1
    smlal r5, r6, r11, r0

.endm

.macro peq_check_rails bits, offset, block
.Lcheck\block\()_\offset:
    // At the lowest admissible high word the low word distinguishes
    // the excluded -2^29 from the rest of this high word's outputs.
    cmp.w r4, #(1 << (\bits - 3))
    bge .Lpositive\block\()_\offset
    cmn.w r4, #(1 << (\bits - 3))
    bgt .Lin_range\block\()_\offset
    blt .Lnegative\block\()_\offset
    cmp.w r3, #(1 << \bits)
    bhs .Lin_range\block\()_\offset
.Lnegative\block\()_\offset:
    mov.w r0, #(1 << 29)
    rsb.w r0, r0, #1
    b .Lclipped\block\()_\offset
.Lpositive\block\()_\offset:
    mov.w r0, #(1 << 29)
    subs r0, #1
.Lclipped\block\()_\offset:
    add.w r12, r12, #1
    mov.w r3, #(1 << (\bits - 1)) // zero fraction, retain the rounding bias
    b .Lupdate\block\()_\offset
.endm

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
    ldm r1, {r7-r11}            // b0, b1, b2, f1, f2
    mov.w r12, #0              // stage clip count
    add.w lr, r2, r3, lsl #3    // address after the final channel sample, at stereo stride
    rsbs r1, r3, #0
    ands r1, r1, #3            // unused slots of the first group
    // Back up the base by the skipped slots. The entry below only touches
    // samples at or after the channel pointer passed to this function.
    sub.w r2, r2, r1, lsl #3
    ldr r0, [sp]
    ldm r0, {r3-r6}             // first lo/hi, second lo/hi
    adds.w r3, r3, #(1 << (\bits - 1))
    adc r4, r4, #0
    cbz r1, .Lgroup\@
    cmp r1, #2
    blo .Lthree\@
    beq .Ltwo\@
    b .Lone\@

.Lgroup\@:
    peq_sample \bits, 0, \@
.Lthree\@:
    peq_sample \bits, 8, \@
.Ltwo\@:
    peq_sample \bits, 16, \@
.Lone\@:
    peq_sample \bits, 24, \@
    adds r2, #32
    cmp r2, lr
    bne .Lgroup\@

    subs.w r3, r3, #(1 << (\bits - 1))
    sbc r4, r4, #0
    pop {r1}
    stm r1, {r3-r6}
    mov r0, r12
    pop {r4-r11, pc}
    peq_check_rails \bits, 0, \@
    peq_check_rails \bits, 8, \@
    peq_check_rails \bits, 16, \@
    peq_check_rails \bits, 24, \@
    .size opendac_peq_block_\bits, .-opendac_peq_block_\bits
.endm

peq_block 28
peq_block 29
peq_block 30
