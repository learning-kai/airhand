FROM python:3.12-slim

WORKDIR /app
COPY server.py admin.html /app/

ENV AUTH_HOST=0.0.0.0 \
    AUTH_PORT=8787 \
    AUTH_DATA_DIR=/data

VOLUME ["/data"]
EXPOSE 8787

CMD ["python3", "-u", "/app/server.py"]
