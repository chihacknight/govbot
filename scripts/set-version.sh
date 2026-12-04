#!/bin/sh
# Stamp MAJOR.MINOR.PATCH into every manifest in this checkout (see scripts/versions.py).
exec python3 "$(dirname "$0")/versions.py" set "$@"
