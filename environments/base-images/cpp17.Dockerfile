FROM alpine:3.21

RUN apk add --no-cache g++ make bash \
    && addgroup -g 65532 -S sandbox \
    && adduser -u 65532 -S sandbox -G sandbox \
    && mkdir -p /workspace

WORKDIR /workspace
