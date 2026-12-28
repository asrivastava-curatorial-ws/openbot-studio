# The OpenBot server, without the desktop app.
#   docker build -t openbot-server .
#   docker run -p 127.0.0.1:7788:7788 -v openbot:/data openbot-server
FROM docker.io/library/rust:1-trixie AS engine
RUN rustup target add wasm32-unknown-unknown
WORKDIR /src
COPY . .
RUN ./scripts/build-wasm.sh

FROM docker.io/library/node:22-trixie-slim AS ui
WORKDIR /src/ui
COPY ui/package.json ui/package-lock.json ./
RUN npm ci
COPY ui .
COPY --from=engine /src/ui/public/openbot.wasm public/
RUN npm run build

FROM engine AS server
COPY --from=ui /src/ui/dist ui/dist
RUN cargo build --release -p openbot-server

FROM docker.io/library/debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl espeak-ng ffmpeg poppler-utils && rm -rf /var/lib/apt/lists/*
RUN useradd --create-home --uid 10001 openbot && mkdir /data && chown openbot /data
COPY --from=server /src/target/release/openbot-server /usr/local/bin/
USER openbot
ENV OPENBOT_HOST=0.0.0.0 OPENBOT_DATA=/data
VOLUME /data
EXPOSE 7788
HEALTHCHECK CMD curl -fs http://127.0.0.1:7788/api/health || exit 1
CMD ["openbot-server"]
