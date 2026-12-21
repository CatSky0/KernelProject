TARGET := riscv64gc-unknown-none-elf
SCHED ?= rr
AGING_MS ?= 200
WAIT_WAKE_PRIORITY ?= 0
WAIT_WAKE_Q0_DEMOTION ?= 0
ifneq ($(WAIT_WAKE_Q0_DEMOTION),0)
ifneq ($(WAIT_WAKE_Q0_DEMOTION),1)
$(error WAIT_WAKE_Q0_DEMOTION must be 0 or 1)
endif
ifneq ($(SCHED),mlfq-aging)
$(error WAIT_WAKE_Q0_DEMOTION=1 requires SCHED=mlfq-aging)
endif
ifneq ($(WAIT_WAKE_PRIORITY),0)
$(error WAIT_WAKE_Q0_DEMOTION=1 requires WAIT_WAKE_PRIORITY=0)
endif
WAIT_WAKE_SUFFIX := -wait-wake-q0
endif
ifneq ($(WAIT_WAKE_PRIORITY),0)
ifneq ($(WAIT_WAKE_PRIORITY),1)
$(error WAIT_WAKE_PRIORITY must be 0 or 1)
endif
ifneq ($(SCHED),mlfq-aging)
$(error WAIT_WAKE_PRIORITY=1 requires SCHED=mlfq-aging)
endif
WAIT_WAKE_SUFFIX := -wait-wake
endif
ifeq ($(SCHED),rr)
SCHED_FLAGS := --no-default-features
else ifeq ($(SCHED),mlfq)
SCHED_FLAGS := --no-default-features --features mlfq
else ifeq ($(SCHED),mlfq-test)
SCHED_FLAGS := --no-default-features --features mlfq-test
else ifeq ($(SCHED),mlfq-accounting-test)
SCHED_FLAGS := --no-default-features --features mlfq-accounting-test
else ifeq ($(SCHED),mlfq-runtime)
SCHED_FLAGS := --no-default-features --features mlfq-runtime
else ifeq ($(SCHED),mlfq-runtime-test)
SCHED_FLAGS := --no-default-features --features mlfq-runtime,mlfq-accounting-test
else ifeq ($(SCHED),mlfq-aging)
SCHED_FLAGS := --no-default-features --features mlfq-aging
else ifeq ($(SCHED),mlfq-runtime-starvation)
SCHED_FLAGS := --no-default-features --features mlfq-starvation-test
else ifeq ($(SCHED),mlfq-aging-test)
SCHED_FLAGS := --no-default-features --features mlfq-aging,mlfq-starvation-test
else
$(error Invalid SCHED "$(SCHED)")
endif
ifeq ($(TRACE),1)
SCHED_FLAGS += --features trace
TRACE_SUFFIX := -trace
endif
ifeq ($(BENCH),1)
SCHED_FLAGS += --features benchmark
BENCH_SUFFIX := -bench
endif
ifeq ($(GATEWAY_STATS),1)
ifneq ($(TRACE),1)
$(error GATEWAY_STATS=1 requires TRACE=1)
endif
SCHED_FLAGS += --features gateway-stats
GATEWAY_SUFFIX := -gateway
endif
KERNEL_TARGET_DIR := target/$(SCHED)$(TRACE_SUFFIX)$(BENCH_SUFFIX)$(WAIT_WAKE_SUFFIX)$(GATEWAY_SUFFIX)$(TARGET_SUFFIX)
DEADLINE_PREEMPT ?= 0
DEADLINE_METRICS ?= 0
ifneq ($(DEADLINE_PREEMPT),0)
ifneq ($(DEADLINE_PREEMPT),1)
$(error DEADLINE_PREEMPT must be 0 or 1)
endif
ifeq ($(filter $(SCHED),mlfq-runtime mlfq-aging mlfq-runtime-test mlfq-aging-test mlfq-runtime-starvation),)
$(error DEADLINE_PREEMPT=1 requires a cumulative runtime policy)
endif
SCHED_FLAGS += --features deadline-preempt
KERNEL_TARGET_DIR := $(KERNEL_TARGET_DIR)-deadline
endif
ifneq ($(DEADLINE_METRICS),0)
ifneq ($(DEADLINE_METRICS),1)
$(error DEADLINE_METRICS must be 0 or 1)
endif
ifneq ($(GATEWAY_STATS),1)
$(error DEADLINE_METRICS=1 requires TRACE=1 and GATEWAY_STATS=1)
endif
SCHED_FLAGS += --features deadline-metrics
KERNEL_TARGET_DIR := $(KERNEL_TARGET_DIR)-timer-stats
endif
ifeq ($(SLEEP_TEST_ALIGN),1)
ifneq ($(SCHED):$(DEADLINE_PREEMPT):$(DEADLINE_METRICS),mlfq-aging:1:1)
$(error SLEEP_TEST_ALIGN=1 requires SCHED=mlfq-aging DEADLINE_PREEMPT=1 DEADLINE_METRICS=1)
endif
SCHED_FLAGS += --features sleep-test-align
KERNEL_TARGET_DIR := $(KERNEL_TARGET_DIR)-align-test
endif
ifeq ($(TRACE_WIDE),1)
ifneq ($(TRACE),1)
$(error TRACE_WIDE=1 requires TRACE=1)
endif
SCHED_FLAGS += --features trace-wide
KERNEL_TARGET_DIR := $(KERNEL_TARGET_DIR)-wide
endif
ifeq ($(RELEASE_PRESSURE_TEST),1)
SCHED_FLAGS += --features release-pressure-test
KERNEL_TARGET_DIR := $(KERNEL_TARGET_DIR)-release-pressure
endif
KERNEL_ELF := $(KERNEL_TARGET_DIR)/$(TARGET)/release/os
INIT ?= initproc
FS_IMG ?= ../user/target/$(TARGET)/release/$(INIT).img
QEMU := qemu-system-riscv64
QEMU_ARGS := -machine virt -m 128M -smp 1 -nographic -bios default \
	-kernel $(KERNEL_ELF) -global virtio-mmio.force-legacy=true \
	-drive file=$(FS_IMG),if=none,format=raw,id=x0 \
	-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0
ifeq ($(ICOUNT),1)
QEMU_ARGS += -icount shift=3,align=off,sleep=off
endif
ifeq ($(SNAPSHOT),1)
QEMU_ARGS += -snapshot
endif

.PHONY: build kernel fs-img run boot gdbserver gdbclient clean

build: kernel fs-img

kernel:
	KERNEL_AGING_MS="$(AGING_MS)" KERNEL_WAIT_WAKE_PRIORITY="$(WAIT_WAKE_PRIORITY)" KERNEL_WAIT_WAKE_Q0_DEMOTION="$(WAIT_WAKE_Q0_DEMOTION)" cargo build --release --locked --target-dir $(KERNEL_TARGET_DIR) $(SCHED_FLAGS)

fs-img:
	$(MAKE) -C ../user build
	cd ../easy-fs-fuse && cargo run --release --locked -- \
		-s ../user/src/bin/ -t ../user/target/$(TARGET)/release/ \
		--init $(INIT) --output "$(CURDIR)/$(FS_IMG)"

run: build
	$(MAKE) boot SCHED=$(SCHED) TRACE=$(TRACE) BENCH=$(BENCH)

boot:
	$(QEMU) $(QEMU_ARGS)

gdbserver: build
	$(QEMU) $(QEMU_ARGS) -s -S

gdbclient:
	gdb-multiarch -ex 'file $(KERNEL_ELF)' -ex 'target remote localhost:1234'

clean:
	cargo clean --target-dir target
