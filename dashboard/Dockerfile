# Frontend assets (Vite) -> public/build
FROM node:26-bookworm-slim AS assets
WORKDIR /app
COPY package.json package-lock.json ./
RUN npm ci
COPY vite.config.ts tsconfig.json ./
COPY resources ./resources
RUN npm run build

# Rust server binary
FROM rust:1-bookworm AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock build.rs ./
COPY .cargo ./.cargo
COPY src ./src
COPY database ./database
COPY tests ./tests
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libcap2-bin \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
# The server reads public/, resources/views/ and storage/ from its working directory.
COPY --from=build /app/target/release/dashboard ./dashboard
# Lets the non-root server bind ports below 1024, such as 80.
RUN setcap cap_net_bind_service=+ep ./dashboard
COPY --from=assets /app/public ./public
COPY resources/views ./resources/views
COPY storage ./storage
RUN chown -R nobody:nogroup storage
USER nobody
ENV APP_ENV=production APP_DEBUG=false SERVER_HOST=0.0.0.0 SERVER_PORT=8000 \
    SESSION_DRIVER=memory CACHE_STORE=memory QUEUE_CONNECTION=sync INERTIA_SSR=false
EXPOSE 8000
CMD ["./dashboard"]
