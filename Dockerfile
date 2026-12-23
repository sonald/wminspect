# Use the official Rust image as base
FROM rust:1-slim-trixie AS builder

# Set the working directory inside the container
WORKDIR /usr/src/app

# Copy the Cargo.toml and Cargo.lock files
COPY Cargo.toml Cargo.lock ./

# Copy the source code
COPY src ./src
COPY sheets ./sheets
COPY benches ./benches

# Build the application
RUN cargo build --release --locked

# Use a smaller base image for the final stage
FROM debian:trixie-slim

# Copy the binary from the builder stage
COPY --from=builder /usr/src/app/target/release/wminspect /usr/local/bin/wminspect

# Create a non-root user
RUN useradd -m -s /bin/bash wminspect

# Switch to non-root user
USER wminspect

# Set the working directory
WORKDIR /home/wminspect

# Set the entrypoint
ENTRYPOINT ["wminspect"]
