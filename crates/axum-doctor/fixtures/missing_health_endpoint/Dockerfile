FROM rust:1 AS build
WORKDIR /app
COPY . .
RUN cargo build --release --locked

FROM debian:stable-slim
COPY --from=build /app/target/release/missing-health-endpoint /usr/local/bin/server
CMD ["server"]
