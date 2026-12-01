#!/usr/bin/env bash
# Downloads the Linux library of the DuckDB version that the `libduckdb-sys` crate in `Cargo.lock`
# needs, and exports its directory for the later steps of the job.
set -euo pipefail

# The crate version `1.MMPP00.x` stands for DuckDB `1.M.P`, with the minor and patch number in
# the second component. For example `1.10505.0` is DuckDB `1.5.5`.
crate_version=$(grep -A1 '^name = "libduckdb-sys"$' Cargo.lock | sed -n 's/^version = "\(.*\)"$/\1/p')
encoded=$(echo "$crate_version" | cut -d. -f2)
duckdb_version="$((encoded / 10000)).$((encoded / 100 % 100)).$((encoded % 100))"

directory="${RUNNER_TEMP:-/tmp}/libduckdb-$duckdb_version"
mkdir -p "$directory"
curl --silent --show-error --fail --location --retry 3 \
  --output "$directory/libduckdb.zip" \
  "https://github.com/duckdb/duckdb/releases/download/v$duckdb_version/libduckdb-linux-amd64.zip"
unzip -oq "$directory/libduckdb.zip" -d "$directory"

# The build script links the library from `DUCKDB_LIB_DIR`. The test programs find it at run
# time through `LD_LIBRARY_PATH`.
{
  echo "DUCKDB_LIB_DIR=$directory"
  echo "LD_LIBRARY_PATH=$directory"
} >> "${GITHUB_ENV:?}"
echo "Using DuckDB $duckdb_version from $directory"
