#!/usr/bin/env bash
# Refresh the JSON schemas the Helm chart's CI job (kubeconform) validates
# against. They're kept in the repo so CI doesn't download them on each run
# (raw.githubusercontent.com downloads failed often enough to flake the job).
#
# Usage: deploy/helm/schemas/refresh.sh
#
# When the chart renders a new kind, add it to KINDS (or CRDS) below and run
# this again; kubeconform fails on a kind with no schema here.
set -euo pipefail

# Keep in step with -kubernetes-version in .github/workflows/ci.yml.
K8S_VERSION=1.31.0

# Built-in kinds, as <kind>-<group>-<version> the way yannh/kubernetes-json-schema
# names its files (the core group has no group part).
KINDS=(
  configmap-v1
  persistentvolumeclaim-v1
  secret-v1
  service-v1
  serviceaccount-v1
  deployment-apps-v1
  horizontalpodautoscaler-autoscaling-v2
  job-batch-v1
  ingress-networking-v1
  networkpolicy-networking-v1
  poddisruptionbudget-policy-v1
)

# CRDs (KEDA), as <group>/<kind>_<version> from datreeio/CRDs-catalog.
CRDS=(
  keda.sh/scaledobject_v1alpha1
  keda.sh/triggerauthentication_v1alpha1
)

here="$(cd "$(dirname "$0")" && pwd)"
k8s_dir="$here/v${K8S_VERSION}-standalone-strict"
crd_dir="$here/crds"

fetch() {
  local url="$1" out="$2" tmp
  tmp="$(mktemp)"
  curl -fsSL --retry 5 --retry-all-errors "$url" -o "$tmp"
  # Compact: the schemas are generated, nobody reads them, and the
  # standalone ones are large.
  python3 -I -c 'import json, sys; json.dump(json.load(open(sys.argv[1])), open(sys.argv[2], "w"), separators=(",", ":"), sort_keys=True)' "$tmp" "$out"
  rm -f "$tmp"
}

rm -rf "$k8s_dir" "$crd_dir"
mkdir -p "$k8s_dir" "$crd_dir"

for kind in "${KINDS[@]}"; do
  fetch "https://raw.githubusercontent.com/yannh/kubernetes-json-schema/master/v${K8S_VERSION}-standalone-strict/${kind}.json" \
    "$k8s_dir/${kind}.json"
done

for crd in "${CRDS[@]}"; do
  mkdir -p "$crd_dir/$(dirname "$crd")"
  fetch "https://raw.githubusercontent.com/datreeio/CRDs-catalog/main/${crd}.json" "$crd_dir/${crd}.json"
done

echo "schemas written under $here"
