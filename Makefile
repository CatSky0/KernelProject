DOCKER_TAG ?= rcore-tutorial-v3:latest
.PHONY: docker build_docker
	
docker:
	docker run --rm -it -v ${PWD}:/mnt -w /mnt --name rcore-tutorial-v3 ${DOCKER_TAG} bash

build_docker: 
	docker build -t ${DOCKER_TAG} --target build .

DEMO_SCHED ?= mlfq-aging
.PHONY: demo demo-boot
demo:
	$(MAKE) -C os run SCHED=$(DEMO_SCHED) TRACE=1 ICOUNT=1 SNAPSHOT=1

demo-boot:
	$(MAKE) -C os boot SCHED=$(DEMO_SCHED) TRACE=1 ICOUNT=1 SNAPSHOT=1

.PHONY: fmt
fmt:
	cd easy-fs && cargo fmt
	cd easy-fs-fuse && cargo fmt
	cd os && cargo fmt
	cd user && cargo fmt



