#!/bin/sh
# Build the extractor and regenerate the wire schema.
# Usage: run.sh <libDir> [out.json]
#   libDir   directory with the server jars (e.g. vendor/mage-server/lib)
#   out.json defaults to ../../schema/xmage-wire.json (relative to this script)
# Env: MVN (default: mvn on PATH), JAVA_HOME (default: java on PATH).
# Normally driven by `xmage-sync schema`.
set -e
HERE="$(cd "$(dirname "$0")" && pwd)"
LIB="${1:?usage: run.sh <libDir> [out.json]}"
OUT="${2:-$HERE/../../schema/xmage-wire.json}"
JAVA="java"
[ -n "$JAVA_HOME" ] && JAVA="$JAVA_HOME/bin/java"
"${MVN:-mvn}" -q -B -f "$HERE/pom.xml" package
"$JAVA" -jar "$HERE/target/schema-extract.jar" "$LIB" "$OUT"
