# Spike S3 of docs/set-o-meter-rust-plan.md: the S1 window on WebKitGTK, under xvfb, for screenshots on a Mac.
# Throwaway, like the other spikes. The repo is copied in, not mounted; only the output folder is mounted:
#
#   ctx=$(mktemp -d); mkdir -p "$ctx/repo/src/set_o_meter" "$ctx/repo/tests" "$ctx/repo/spikes"
#   cp -R icons "$ctx/repo/"; cp -R src/set_o_meter/ui "$ctx/repo/src/set_o_meter/"; cp -R tests/golden "$ctx/repo/tests/"
#   rsync -a --exclude target --exclude gen spikes/shell "$ctx/repo/spikes/"; cp spikes/linux/* "$ctx/"
#   docker build --platform linux/amd64 -t som-s3 "$ctx" && docker run --rm --platform linux/amd64 -v "$PWD/out:/out" som-s3
FROM --platform=linux/amd64 ubuntu:22.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates build-essential pkg-config \
    libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libssl-dev xvfb x11-utils imagemagick dbus-x11 fonts-dejavu-core \
    && rm -rf /var/lib/apt/lists/*
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
ENV PATH=/root/.cargo/bin:$PATH
COPY repo /repo
WORKDIR /repo/spikes/shell
RUN cargo build
COPY run.sh /run.sh
CMD ["bash", "/run.sh"]
