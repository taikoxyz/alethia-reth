FROM rust:1.100.0-bookworm AS build

WORKDIR /app

RUN apt-get update && \
  apt-get install -y libclang-dev && \
  rm -rf /var/lib/apt/lists/*

COPY ./ .

RUN cargo build --profile maxperf --locked

FROM debian:bookworm-slim

RUN apt-get update && \
  apt-get install -y jq curl ca-certificates && \
  rm -rf /var/lib/apt/lists/*

WORKDIR /app

COPY --from=build /app/target/maxperf/alethia-reth ./
