#!/usr/bin/env bash
#
# Install upstream CRDs and a status-only Gateway API fixture on a local kind
# context. Pass --experimental to include the TCPRoute and UDPRoute CRDs.
# Requires kubectl and jq.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VERSION="v1.5.0"
CHANNEL="standard"
if [[ "${1:-}" == "--experimental" ]]; then
  CHANNEL="experimental"
fi
CONTEXT="$(kubectl config current-context)"
if [[ "$CONTEXT" != kind-* ]]; then
  echo "Select a local kind context before installing the Gateway fixture." >&2
  exit 1
fi
kubectl config get-contexts "$CONTEXT" >/dev/null

kubectl apply --server-side -f "https://github.com/kubernetes-sigs/gateway-api/releases/download/$VERSION/$CHANNEL-install.yaml"
CRDS=(gatewayclasses gateways listenersets httproutes grpcroutes tlsroutes referencegrants backendtlspolicies)
if [[ "$CHANNEL" == experimental ]]; then
  CRDS+=(tcproutes udproutes)
fi
for plural in "${CRDS[@]}"; do
  kubectl wait --for=condition=Established --timeout=60s "crd/$plural.gateway.networking.k8s.io"
done
for namespace in staging prod; do
  kubectl create namespace "$namespace" --dry-run=client -o yaml | kubectl apply -f -
done
kubectl apply -f "$HERE/gateway/standard.yaml"
if [[ "$CHANNEL" == experimental ]]; then
  kubectl apply -f "$HERE/gateway/experimental.yaml"
fi

# Record a fixed controller outcome using the current generation. The fixture
# deploys no dataplane and the app can exercise high-fidelity status offline.
condition() {
  jq -n --arg type "$1" --arg status "$2" --arg reason "$3" --arg message "$4" \
    --argjson generation "$generation" --arg time "$now" \
    '{type:$type,status:$status,reason:$reason,message:$message,observedGeneration:$generation,lastTransitionTime:$time}'
}

status() {
  local resource="$1" name="$2" resolved_reason="${3:-ResolvedRefs}"
  local ref_status="True" message="All references resolved"
  local object generation now accepted programmed resolved patch
  object="$(kubectl -n staging get "$resource" "$name" -o json)"
  generation="$(jq -r .metadata.generation <<< "$object")"
  now="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  if [[ "$resolved_reason" != ResolvedRefs ]]; then
    ref_status="False"
    message="Backend is missing or is outside the scope of the ReferenceGrant"
  fi
  accepted="$(condition Accepted True Accepted "Accepted by the fixture controller")"
  programmed="$(condition Programmed True Programmed "Programmed by the fixture controller")"
  resolved="$(condition ResolvedRefs "$ref_status" "$resolved_reason" "$message")"
  patch="$(jq -c --argjson accepted "$accepted" --argjson programmed "$programmed" \
    --argjson resolved "$resolved" '
    if .kind == "GatewayClass" then
      {status:{conditions:[$accepted]}}
    elif .kind == "Gateway" or .kind == "ListenerSet" then
      {status:{conditions:[$accepted,$programmed],listeners:[
        .spec.listeners[] | {name,attachedRoutes:1,supportedKinds:[{kind:"HTTPRoute"}],conditions:[$accepted,$programmed,$resolved]}
      ]}}
    elif .kind == "BackendTLSPolicy" then
      {status:{ancestors:[{ancestorRef:{group:"gateway.networking.k8s.io",kind:"Gateway",name:"k7s-fixture",namespace:"staging"},controllerName:"k7s.io/gateway-fixture",conditions:[$accepted,$resolved]}]}}
    else
      {status:{parents:[.spec.parentRefs[] | {parentRef:.,controllerName:"k7s.io/gateway-fixture",conditions:[$accepted,$resolved]}]}}
    end' <<< "$object")"
  kubectl -n staging patch "$resource" "$name" --type merge --subresource=status -p "$patch"
}

status gatewayclass k7s-fixture
status gateway k7s-fixture
status listenerset k7s-fixture-listeners
status httproute k7s-fixture-http
status httproute k7s-fixture-http-missing BackendNotFound
status httproute k7s-fixture-http-denied RefNotPermitted
status grpcroute k7s-fixture-grpc
status tlsroute k7s-fixture-tls
status backendtlspolicy k7s-fixture-backend-tls
if [[ "$CHANNEL" == experimental ]]; then
  status tcproute k7s-fixture-tcp
  status udproute k7s-fixture-udp
fi
