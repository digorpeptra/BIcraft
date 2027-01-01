# Running the server on Kubernetes

A chart installs one workspace: one pod, one volume, one address. To make and stop workspaces on demand, install
[the controller](controller.md) instead. Read [Running the server](web-deployment.md) first: all of it holds here.

- [The image](#the-image)
- [Install a workspace](#install-a-workspace)
- [How large](#how-large)
- [Let people sign in](#let-people-sign-in)
- [Several pods for readers](#several-pods-for-readers)
- [Upgrades and stops](#upgrades-and-stops)
- [Without Helm](#without-helm)
- [What the chart holds to](#what-the-chart-holds-to)
- [Limits](#limits)

## The image

None is published: build it, and push it to a registry of yours.

```sh
docker build -f deploy/docker/Dockerfile -t registry.example.com/bicraft:local .
docker push registry.example.com/bicraft:local
```

It holds the program and nothing else: no shell, no package manager. It runs as user 65532. It refuses to start until people can
sign in.

**Japanese, Chinese and Korean** need a font, which the image does not hold: without one their letters are boxes, in
the reports and in the files a server makes. Take it from your own image, made over BIcraft's:

```dockerfile
FROM debian:stable-slim AS fonts
RUN apt-get update && apt-get install -y --no-install-recommends fonts-noto-cjk

FROM registry.example.com/bicraft:local
COPY --from=fonts /usr/share/fonts/opentype/noto /usr/share/fonts/noto
```

Arabic, Hebrew and the scripts of India are added the same way (`fonts-noto-core`, in `/usr/share/fonts/truetype/noto`).

## Install a workspace

**1. A token for the agent**, and its entry in a Secret:

```sh
docker run --rm registry.example.com/bicraft:local token create --name agent
```

Put the entry in `tokens.json`, as `{"tokens": [ENTRY]}`, then:

```sh
kubectl create namespace bi
kubectl -n bi create secret generic bicraft-tokens --from-file=tokens.json
```

**2. The workspace** `sales`, for a report of some 10 million rows:

```sh
helm install sales deploy/helm/bicraft -n bi \
  --set image.repository=registry.example.com/bicraft --set image.tag=local \
  --set workspace.id=sales \
  --set auth.apiTokens.existingSecret=bicraft-tokens \
  --set 'auth.grants={token:agent=sales}' \
  --set model.memoryLimitMiB=1152 --set model.cpu=2 --set persistence.size=50Gi
```

**3. A report**, sent through the cluster's own door:

```sh
kubectl -n bi port-forward svc/sales-bicraft 7878:7878
curl -H 'Host: sales-bicraft:7878' -H "Authorization: Bearer $TOKEN" \
  -T model.pbix http://127.0.0.1:7878/w/sales/files/model.pbix
```

The server answers only names it knows, hence the `Host`. Inside the cluster an agent uses
`http://sales-bicraft.bi.svc:7878/w/sales/mcp`; from outside, turn on `ingress` or `httpRoute` and set `auth.publicUrl`
([every value](kubernetes-values.md)).

## How large

| Rows of the largest table | `model.memoryLimitMiB` | The pod gets | `model.cpu` |
|---|---|---|---|
| 1 million | 320 | 736 Mi | 1 |
| 10 million | 1152 | 1984 Mi | 2 |
| 100 million | 8128 | 12448 Mi | 4 to 8 |

- The pod gets the limit, half of it and 256 MB: the chart counts it. With less memory the server uses the disk and slows
  down.
- If readers read while an editor has unsaved work, count the model twice.
- `spill.sizeLimit`: the size of the largest model unpacked. `persistence.size`: the reports, and once more the largest one, as
  a save is written beside the file it replaces.

## Let people sign in

**With your provider**, for agents and programs. The pod must be let out to it:

```yaml
auth:
  publicUrl: https://bi.example.com
  oidc:
    issuers: ["https://login.example.com"]
    audiences: ["bicraft"]
  grants: ["role:editor=*"]
ingress:
  enabled: true
  hosts: [bi.example.com]
  tls: [{secretName: bi-tls, hosts: [bi.example.com]}]
networkPolicy:
  egressCidrs: ["203.0.113.0/24"]        # the provider's addresses
```

A provider whose addresses change needs `networkPolicy.cilium.fqdns`, or the like of your network plugin.

**With a sign-in proxy**, for people in a browser. Let only the proxy in:

```yaml
auth:
  trustedProxy:
    cidrs: ["10.42.0.0/16"]              # the proxy's pods
  readerGrants: ["group:bi-team=*"]
  publicUrl: https://bi.example.com
networkPolicy:
  ingressFrom:
    - namespaceSelector: {matchLabels: {kubernetes.io/metadata.name: oauth2-proxy}}
```

The proxy must remove these headers from what people send. Each provider and each proxy:
[identity providers](identity-providers.md). For more than names and grants, put [the settings file](auth.md#the-settings-file) in
`auth.config`.

## Several pods for readers

When nobody edits the reports there, several pods can serve them. Put the files on a volume with a first release, then:

```sh
helm install sales-read deploy/helm/bicraft -n bi -f my-values.yaml \
  --set server.readOnly=true --set replicaCount=3 --set podDisruptionBudget.enabled=true \
  --set persistence.existingClaim=sales-workspace
```

Everyone is a reader there, and the volume is mounted read-only. On several nodes it must be of a kind they can share
(`ReadOnlyMany`, `ReadWriteMany`). Keep each reader on one pod, with your ingress' sticky sessions.
With `viewer.logins.enabled=true` and a `ReadWriteMany` volume for it, a reader sent to another pod stays signed in. The chart refuses several pods
that may write.

## Upgrades and stops

The pod is told to stop, refuses new requests, leaves 30 s to those that run and goes; the next one starts only then, so people
wait meanwhile. **Nothing is saved for anyone.** Unsaved work is on a small volume of its own (`recovery`, on by default) and is
offered when the file is opened again. Browsers sign in again, unless `viewer.logins.enabled`.

`helm uninstall` leaves the volume: delete the claim yourself when you no longer want the reports.

## Without Helm

`deploy/manifests/` holds the same objects for a workspace `main` in the namespace `bicraft`:

```sh
kubectl create namespace bicraft
kubectl -n bicraft create secret generic bicraft-tokens --from-file=tokens.json
kubectl apply -k deploy/manifests
```

To change its size, keep the memory of the pod at `BICRAFT_MEMORY_LIMIT`, half of it and 256 MB; `BICRAFT_SCAN_THREADS` at its
processors; and `terminationGracePeriodSeconds` above `--shutdown-grace`. `ingress.yaml` and `servicemonitor.yaml` are beside, to
edit and apply.

## What the chart holds to

Not values, on purpose:

- the pod runs as a plain user, on a read-only file system, without any capability, and without the cluster's own token. It meets
  the `restricted` level of Kubernetes;
- a workspace that may be written has one pod, never two at once;
- the temporary folder is on disk, not in memory;
- the pod reaches nothing but the names' server until you allow addresses (`networkPolicy.egressCidrs`), and `/metrics` is on a
  port of its own, **without a sign-in**: say who may read it with `metrics.scrapeFrom`.

The network rules need a network plugin that enforces them.

## Limits

- Tried on a cluster of one node, made for the test; not on a cloud's.
- The image is neither signed nor scanned; no list of alerts comes with the chart.
- Sums prepared for the reports are made again at each start.

What each check of the chart proves, and its last runs: [the note for developers](../dev/kubernetes.md#validation).
