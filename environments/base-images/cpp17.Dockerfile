FROM alpine:3.21

RUN apk add --no-cache g++ make bash

WORKDIR /workspace
