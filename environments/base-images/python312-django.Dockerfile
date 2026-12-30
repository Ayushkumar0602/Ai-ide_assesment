FROM python:3.12-slim

ENV PYTHONDONTWRITEBYTECODE=1 \
    PYTHONUNBUFFERED=1 \
    PATH=/opt/venv/bin:$PATH

RUN python3 -m venv /opt/venv \
    && /opt/venv/bin/pip install --no-cache-dir --upgrade pip \
    && groupadd --gid 65532 sandbox \
    && useradd --uid 65532 --gid 65532 --create-home --shell /bin/sh sandbox \
    && mkdir -p /workspace \
    && chmod -R a+rX /opt/venv

WORKDIR /workspace
