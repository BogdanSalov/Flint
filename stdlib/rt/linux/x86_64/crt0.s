# Minimal Linux/x86-64 process entry. No C or hosted runtime.
.intel_syntax noprefix
.text
.p2align 4
.globl _start
.type _start, @function
.hidden __flint_rt_start
_start:
    xor ebp, ebp
    cld
    # Linux initial stack:
    # argc, argv[0..argc], NULL, envp[0..], NULL, auxv pairs.
    mov rdi, QWORD PTR [rsp]       # argc: usize
    lea rsi, [rsp+8]              # argv: pointer to nullable pointer slots
    lea rdx, [rsi+rdi*8+8]        # envp, including its terminating NULL
    mov rcx, rdx
.Lflint_find_auxv:
    cmp QWORD PTR [rcx], 0
    lea rcx, [rcx+8]
    jne .Lflint_find_auxv          # rcx now points at auxv
    # Preserve the original kernel-owned argument/environment data.
    # SysV requires RSP to be 16-byte aligned immediately before CALL.
    and rsp, -16
    call __flint_rt_start
    ud2                           # startup must never return
.size _start, .-_start

.p2align 4
.globl __flint_rt_exit
.type __flint_rt_exit, @function
__flint_rt_exit:
    # Linux exit_group(status), terminating the whole process.
    # The status is already in EDI from the native ABI.
    mov eax, 231
    syscall
    ud2                           # syscall never returns on success
.size __flint_rt_exit, .-__flint_rt_exit

.section .note.GNU-stack,"",@progbits
