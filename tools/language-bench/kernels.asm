; The vertical loop in hand-written AVX2 assembly (System V ABI).
; rdi ring, rsi rows, rdx weights, rcx taps, r8 out, r9 len
default rel
global asm_vertical
section .text
asm_vertical:
    push rbx
    xor r10, r10
.block:
    lea rax, [r10 + 32]
    cmp rax, r9
    ja .done
    vxorps ymm0, ymm0, ymm0
    vxorps ymm1, ymm1, ymm1
    vxorps ymm2, ymm2, ymm2
    vxorps ymm3, ymm3, ymm3
    xor r11, r11
    align 16
.tap:
    mov rbx, [rsi + r11*8]
    add rbx, r10
    lea rbx, [rdi + rbx*4]
    vbroadcastss ymm4, [rdx + r11*4]
    vmulps ymm5, ymm4, [rbx]
    vmulps ymm6, ymm4, [rbx + 32]
    vmulps ymm7, ymm4, [rbx + 64]
    vmulps ymm8, ymm4, [rbx + 96]
    vaddps ymm0, ymm0, ymm5
    vaddps ymm1, ymm1, ymm6
    vaddps ymm2, ymm2, ymm7
    vaddps ymm3, ymm3, ymm8
    inc r11
    cmp r11, rcx
    jb .tap
    vmovups [r8 + r10*4], ymm0
    vmovups [r8 + r10*4 + 32], ymm1
    vmovups [r8 + r10*4 + 64], ymm2
    vmovups [r8 + r10*4 + 96], ymm3
    mov r10, rax
    jmp .block
.done:
    vzeroupper
    pop rbx
    ret
section .note.GNU-stack noalloc noexec nowrite progbits
