//! Compact Cortex-M3 byte copies. The generic EABI and C entries share an
//! aligned bulk path and handle arbitrary alignment without unaligned loads.

core::arch::global_asm!(
    r#"
    .pushsection .text.memmove,"ax",%progbits
    .thumb
    .global memmove
    .type memmove,%function
    .thumb_func
memmove:
    cbz r2, 9f
    cmp r0, r1
    beq 9f
    bhi 4f
    .global memcpy
    .type memcpy,%function
    .thumb_func
memcpy:
    mov r3, r0
    // Forward. Use multiple transfers only when both addresses are aligned.
    orr r12, r1, r3
    tst r12, #3
    bne 2f
    cmp r2, #16
    blo 8f
    push {r4-r7}
1:
    ldmia r1!, {r4-r7}
    stmia r3!, {r4-r7}
    subs r2, #16
    cmp r2, #16
    bhs 1b
    pop {r4-r7}
8:
    cmp r2, #4
    blo 2f
    ldr r12, [r1], #4
    str r12, [r3], #4
    subs r2, #4
    b 8b
2:
    cbz r2, 9f
3:
    ldrb r12, [r1], #1
    strb r12, [r3], #1
    subs r2, #1
    bne 3b
    bx lr
4:
    mov r3, r0
    // Backward. Pre-decrement from one past each range before accessing it.
    add r1, r2
    add r3, r2
    orr r12, r1, r3
    tst r12, #3
    bne 6f
    cmp r2, #16
    blo 6f
    push {r4-r7}
5:
    ldmdb r1!, {r4-r7}
    stmdb r3!, {r4-r7}
    subs r2, #16
    cmp r2, #16
    bhs 5b
    pop {r4-r7}
6:
    cbz r2, 9f
7:
    ldrb r12, [r1, #-1]!
    strb r12, [r3, #-1]!
    subs r2, #1
    bne 7b
9:
    bx lr
    .size memmove, . - memmove
    .size memcpy, 4b - memcpy
    .global __aeabi_memcpy, __aeabi_memcpy4, __aeabi_memcpy8
    .thumb_set __aeabi_memcpy, memcpy
    .thumb_set __aeabi_memcpy4, memcpy
    .thumb_set __aeabi_memcpy8, memcpy
    .global __aeabi_memmove, __aeabi_memmove4, __aeabi_memmove8
    .thumb_set __aeabi_memmove, memmove
    .thumb_set __aeabi_memmove4, memmove
    .thumb_set __aeabi_memmove8, memmove
    .popsection
    "#,
    options(raw),
);
