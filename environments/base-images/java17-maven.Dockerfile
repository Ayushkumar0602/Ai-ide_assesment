FROM maven:3.9-amazoncorretto-17-alpine

ENV MAVEN_OPTS="-Dmaven.repo.local=/opt/m2"
RUN mkdir -p /opt/m2 /workspace \
    && addgroup -g 65532 -S sandbox \
    && adduser -u 65532 -S sandbox -G sandbox \
    && chmod -R a+rX /opt/m2

WORKDIR /workspace
