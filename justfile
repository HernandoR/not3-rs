# List the recipes.
default:
    @just --list

# Install system packages, Rust, Node.js, pnpm and the JS dependencies (Ubuntu only).
setup:
    scripts/setup-ubuntu.sh
