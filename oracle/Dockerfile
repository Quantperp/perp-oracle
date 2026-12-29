FROM rust:1.97-bookworm AS build
WORKDIR /oracle
COPY Cargo.toml Cargo.lock markets.json feed.sha256 market.sha256 ./
COPY src/ src/
RUN cargo build --locked -j 2 && strip target/debug/quantperp-oracle

FROM debian:bookworm-slim
COPY --from=build /oracle/target/debug/quantperp-oracle /usr/local/bin/
USER 65534:65534
ENTRYPOINT ["/usr/local/bin/quantperp-oracle"]
CMD ["verify","flood"]
