# Native SysV -> Linux syscall ABI: nr, a1..a6.
# Only caller-saved registers are modified; RCX and R11 are clobbered by syscall.
.intel_syntax noprefix
.text
.p2align 4
.globl __flint_sys_invoke
.hidden __flint_sys_invoke
.type __flint_sys_invoke, @function
__flint_sys_invoke:
    mov rax, rdi
    mov rdi, rsi
    mov rsi, rdx
    mov rdx, rcx
    mov r10, r8
    mov r8, r9
    mov r9, QWORD PTR [rsp+8]
    syscall
    ret
.size __flint_sys_invoke, .-__flint_sys_invoke
.section .note.GNU-stack,"",@progbits
