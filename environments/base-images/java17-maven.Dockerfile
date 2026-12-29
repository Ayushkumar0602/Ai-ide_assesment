FROM maven:3.9-eclipse-temurin-17-alpine

ENV MAVEN_OPTS="-Dmaven.repo.local=/opt/m2"
RUN mkdir -p /opt/m2

WORKDIR /workspace
