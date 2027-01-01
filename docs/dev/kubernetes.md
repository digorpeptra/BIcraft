# How the Kubernetes packaging is made

`deploy/` and `crates/controller`: the image, the two charts, the workspace controller, and how they are checked. This page says how they are made and what each choice protects. What it was
before, and the runs: [the history](../history/kubernetes.md).

| Subject | Page |
|---|---|
| How to install a workspace, or the controller | [Kubernetes](../server/kubernetes.md), [the controller](../server/controller.md) |
| Every value of the charts | [kubernetes-values.md](../server/kubernetes-values.md) |
| How the server itself works: sessions, stop, probes, what several servers share | [web-deployment.md](web-deployment.md) |
| What an attacker would try behind the controller | [security.md](security.md#behind-the-workspace-controller) |

| Part | Where |
|---|---|
| The image | `deploy/docker/Dockerfile` |
| The chart of one workspace | `deploy/helm/bicraft/` |
| The same without Helm | `deploy/manifests/` |
| The controller, and its chart | `crates/controller`, `apps/bicraft-cli/src/controller_cmd.rs`, `deploy/helm/bicraft-controller/` |
| The dashboard | `deploy/grafana/bicraft-dashboard.json` |
| The checks | `xtask/src/deploy/` |

What a change must respect:

- **The packaging cannot drift from the program.** `cargo xtask deploy check` reads both: an option, a variable, a value or a metric that does not exist is an error. Run it after any change to
  `deploy/`, and to the options of `serve`.
- **The pod is described three times**: the chart, the manifests, and `crates/controller/src/render.rs`. A change of one is a change of all; the check covers the first two, the unit tests of
  `render.rs` the third.
- **A new option of `serve`** that a cluster needs gets a value in the chart, its line in `render.rs` and in the controller's configuration, and its row in
  [the page of the values](../server/kubernetes-values.md). `server.extraArgs` serves meanwhile.
- **What protects is not a value.** Nobody can turn off the plain user, the read-only file system or the single writer from `values.yaml`.
- Nothing here is published: the image is built by whoever runs it.

## The image

A static musl binary on an empty base: no shell, no package manager, no certificate store. The certificates of the HTTPS clients are compiled in; an organization's own come from the file
`BICRAFT_CA_FILE` names ([proxy.md](proxy.md#certificates)).

- **The build** compiles the browser app, then `bicraft-cli` with the profile of the releases and `--locked`. The version of wasm-bindgen must be that of `Cargo.lock`. A binary without the app is
  refused, one built beforehand too (`build-info`).
- **A binary built beforehand** goes in with `--build-arg BINARY_SOURCE=prebuilt --build-context prebuilt=DIR`. It must be a musl one: the releases' binary links glibc and does not run on an
  empty base.
- **The base images** are named by tag and by digest; change both together.
- The licences of what is embedded travel in `/usr/share/doc/bicraft`.
- User 65532, a number since there is no `/etc/passwd`. `/srv/bicraft` is theirs, `/tmp` is for spill files.
- The entry point is `bicraft-cli serve` on every address, **which refuses to start until people can sign in**. The controller's chart names its own command over it.

## One workspace, one pod

The chart `bicraft` installs one workspace. A pod for each gives the model a memory limit of its own, and keeps customers apart: one that runs out of memory takes nobody with it.

| Choice | Protects from |
|---|---|
| `replicas: 1`, `Recreate`, unless `server.readOnly` | two sessions that save the same files |
| the volume at `<root>/<workspace>`, `ReadWriteOnce`, kept at `helm uninstall` | reports lost with a release |
| `/tmp` on a disk-backed `emptyDir` with a size | spill files counted as the pod's memory, which would defeat the limit |
| journals and logins on claims of their own, outside the root | unsaved work listed and downloaded with the files |
| `runAsNonRoot`, `readOnlyRootFilesystem`, no capability, seccomp, no escalation | a hole in the program used against the node; the pod meets the `restricted` level |
| no service account token | the cluster's API reached from a query |
| `enableServiceLinks: false` | a Service called `bicraft`, for which Kubernetes would set `BICRAFT_…` variables |
| a `NetworkPolicy`: in on the ports, out to the names' server alone | data sent elsewhere. Addresses are added by `networkPolicy.egressCidrs`, names with Cilium |
| the tokens' hashes, the sign-in settings, certificates and the embed secret mounted as files | a secret in the environment, and a restart for each new token: the server reads the changed file. The few that are variables (Databricks, the proxy, the control channel) come from a Secret by reference |
| `terminationGracePeriodSeconds` above `--shutdown-grace` | a stop cut in the middle |

`bicraft.validate` (`_helpers.tpl`) refuses what the server would refuse at its start, or what would lose data, with a sentence: no way to sign in, no grant, several writers, a folder of journals
inside the root, logins shared by several pods. A new rule of `serve_cmd.rs` on two options goes there too.

`bicraft.allowedHosts` gives the server the names it may answer: those of the Service, the ingress and the route. The ingress sends it `/w/<workspace>/` and the OAuth metadata only, so the probes
stay inside.

With `tls.secretName` the probes speak HTTPS. With `tls.requireClientCert` they move to the metrics port, since a kubelet has no certificate to show.

### Sizing

**The pod's memory is `BICRAFT_MEMORY_LIMIT`, half of it again, and 256 MiB** ([why](memory-and-files.md#what-a-server-holds-beyond-its-limit)). The rule is written in `bicraft.podMemoryMiB`, in
`pod_memory_mib` of the controller and in the check, which compares the first and the manifests with its own.

`BICRAFT_SCAN_THREADS` is the processor limit, written out so that a pod does the same on every node; `BICRAFT_AGG_THREADS` is a quarter of it. The processors are whole numbers for that reason.

### Read replicas

With `server.readOnly`, several pods serve one folder and none writes ([read-only servers](server-mode.md#read-only-servers)). The chart then mounts the files read-only, leaves out the
journal, rolls its updates and may keep some pods through a node's drain. `replicaCount` above 1 is refused without it, and the check wants these lines inside the `server.readOnly` block.

A reader's page lives in one pod, and the Service does not know it: the ingress has to keep a reader on one. With `viewer.logins.enabled` the pods share the logins; the chart refuses that
with several pods unless the claim is `ReadWriteMany` ([auth.md](auth.md#logins-kept-across-restarts)).

### Metrics in a cluster

The figures have a port of their own, bound to the pod's address (`$(POD_IP)`), named `metrics`. They ask for no sign-in, so the `NetworkPolicy` says who may read them (`metrics.scrapeFrom`;
any pod if empty). Annotations on the pod serve plain scrapers; the Prometheus Operator gets a headless Service and a `ServiceMonitor`. The main Service and the ingress never lead there.

The chart of the controller has the same under `metrics`, off at first: the port of the controller (`crates/controller/src/metrics.rs`) and of each pod it makes (`render.rs`), the
annotations, and a rule of each `NetworkPolicy`. The Services and the gateway lead to neither. It makes no `ServiceMonitor`.

## Plain manifests

`deploy/manifests/` is the chart rendered by hand for a workspace `main`. It is also what the program is tried with: `deploy smoke` starts `bicraft-cli` with exactly its arguments and variables.

## The controller

One release makes, starts, stops and serves the workspaces of a namespace. It is one program, `bicraft-cli controller`, in the same image, with two halves that share a state (`Controller`):

```text
callers ─▶ ingress ─▶ gateway ─▶ Service bws-<id> ─▶ pod bws-<id> (bicraft-cli serve)
                        │ who runs, who asks
                     reconciler ─▶ the cluster's API
```

**Why the gateway stands in the way of every request**, and not the ingress alone: it sees each request, so the idle stop is exact; it can wake a workspace and hold the request meanwhile; it
works with any ingress; and the workspaces' network rule is one line, "the controller only". The price is one more hop, and one process that carries all the bytes.

### The resource

`BicraftWorkspace` (`bws`) is the truth; the HTTP API only writes and deletes such objects ([its fields](../server/controller.md#make-a-workspace)). `spec.rs` checks an object against the
administrator's settings.

- **A user names a size class, never memory or processors.** Same for the ways out (`egress`), and for the disk: a volume above the class's largest is refused.
- An object that does not pass is `Failed`, with the reason, and nothing is made for it.
- **A reader written as an object must name roles**, else the workspace opens to none of the people it names: a misspelt field must not make a reader who sees everything. The CRD leaves
  these entries open (`x-kubernetes-preserve-unknown-fields`) so that the controller can say so itself.
- A name has 40 characters at most, so that the names made from it stay within 63.
- `bicraft.dev` is the group until the project has a domain. `crd.group` changes it everywhere, which is why the CRD is a template. It outlives the release: deleting it would delete every
  workspace.

### The reconciler

`reconcile_all` runs every `controller.intervalSeconds`, and at once after a change made through the API. It lists the workspaces and their Deployments, computes the objects they should
have, applies those that differ, and writes the status.

- **It keeps nothing it needs.** Whether a workspace is awake is read back from its Deployment's replicas after a restart.
- Objects go by server-side apply, one call each, under the name `bicraft-controller`. What was applied is compared by a hash; after 5 minutes it is applied again, which repairs a change
  made by hand.
- It reads by asking again, not by a watch: enough for tens of workspaces.

| Object | Name | Note |
|---|---|---|
| Deployment, Service, NetworkPolicy | `bws-<id>` | 0 or 1 pod |
| volumes | `bws-<id>-data`, `bws-<id>-recovery` | the second holds the journals, and the logins if they are kept |
| Deployment, headless Service, NetworkPolicy of the replicas | `bwr-<id>` | a prefix of its own: `bws-<id>-read` may be another workspace's |

**The controller deletes nothing but workspaces.** Their objects carry an owner reference, and the cluster collects them. A volume carries one only with `reclaimPolicy: Delete`; otherwise it
stays, and a workspace made again under the name takes it back.

**Idle stop.** Each request counts from its arrival to its last byte (`Controller::begin`). A workspace without one for its idle time goes to 0 pods; an open page counts, as its event stream is a
request.

### The gateway

`gateway.rs`, for each request:

1. answers the probes; `/readyz` is 503 until a first pass has reached the cluster's API;
2. checks `Host`;
3. signs the caller in with the code of the server (`bicraft-auth`);
4. finds their access from the chart's grants and the workspace's, read once together; none is a 404, and **wakes nothing**;
5. wakes the workspace if it sleeps, and waits for its `/readyz`, `workspaces.wakeTimeoutSeconds` at most;
6. writes the head again and passes the rest through, a thread for each direction, nothing kept in memory.

**The pod believes the gateway alone.** The head it gets has neither the caller's credentials nor any identity header they sent. It has `X-Bicraft-Gateway-User`, `-Email` and `-Groups`; the
last ends with the access that was found, `bicraft-gateway-editor`, `-reader`, or `-owner` where embed tokens are on; a caller's own group with that prefix is dropped. The pod takes these
headers from the controller's address only (`BICRAFT_TRUSTED_PROXIES`), and its `NetworkPolicy` lets nobody else in. So a new controller address restarts the awake workspaces, unless
`workspaces.gatewayTrustedCidrs` names a range.

`Host` becomes the Service's name, so the pod could not know the origin a browser sends: `render.rs` gives it the public address as `--allow-origin`.

**Model roles.** A reader's roles, user name and custom data travel in `X-Bicraft-Gateway-Scope` (`crates/auth/src/scope.rs`), made for each request, naming the workspace.

- Every reader has one; "no role" is written as an empty list. A missing scope closes the workspace, a damaged one is a 400.
- A reader held to roles is in no access group. An older pod, which does not know the scope, therefore opens nothing to them.
- Before each such request the gateway asks the pod's `/readyz` whether it applies scopes (`X-Bicraft-Enforces`), and answers 503 otherwise: an update never shows somebody too much.
- Two grants that give one reader two custom data are a 403.

Test: `readers_behind_the_gateway_see_their_model_roles` (`controller_cmd.rs`) puts the gateway before real servers.

**The embed page** has no credential, so it wakes nothing and does not count as use. While the workspace sleeps, `waiting.rs` answers in its place, with the same page for any name: a script
shows the embed token to the gateway, which checks it, wakes the workspace, and the page loads again ([embedding.md](embedding.md)). The other requests of a frame carry their token through,
once it is checked.

**The API** (`/api/v1/workspaces`, [its requests](../server/controller.md#make-a-workspace)): a name is checked before it becomes a part of an address of the cluster. A reader is told
neither who else may open a workspace nor why it failed, and the cluster's own words go to administrators and to the log.

The gateway takes 512 connections, 64 for one address (`controller.maxConnections`, `.maxConnectionsPerAddress`). Behind an ingress every reader is at its address. The event stream of an
open page lasts as long as the page: it does not count for its address, and all of them take half of the connections at most. The pod limits how many pages one reader has open.

### Two controllers

With `controller.replicas: 2`, one leads and the other stands by, not serving. The idle stop needs one process that sees every request: two gateways would have to agree before each stop.

**The lease** (`leader.rs`) is a Kubernetes `Lease` with the release's name.

- It lasts 15 s and is renewed each 2 s. A renewal names the version it read, so the cluster refuses one of two takers.
- **No date decides.** The leader counts its 15 s from before it sent the renewal, the other from after it saw the last change, each on its own steady clock: the second count ends after the
  first.
- **Every write to the cluster goes through the lease** (`Leased`): refused with 5 s or less left, and each call is given up after 5 s. So a leader cut off has none running when another begins.
- A leader that cannot renew writes no more and is not ready, but goes on passing requests to the workspaces that run. One that sees another leader stops, with code 4, and starts again
  standing by.
- Stopped, it gives the lease back, and the other leads in some 2 s. Dead, up to 17 s.
- A new leader starts from what the cluster says, and stops nothing for idleness until the idle time has passed, and with it the grace and the lease of the one before.

What it costs: the one that stands by is never ready, which `kubectl rollout status` waits for and alerts notice; an update replaces both at once. A ready one would need rights over pods.
The pods must trust a range of addresses, so the network rules matter more.

### Read replicas of a workspace

`spec.readReplicas` adds pods of `bicraft-cli serve --read-only` on the same volume, that wake and sleep with the workspace. They get no journal, no control channel, no embed secret and no
editor's grant.

- Readers go there; editors and frames stay on the workspace's own pod, which alone knows the embed tokens revoked. With no replica ready, that pod serves readers too.
- **A reader stays on one pod**, where their page lives (`replicas.rs`): chosen from their name among the ready ones, kept while it stands and until they have been away an hour.
- On a `ReadWriteOnce` volume, every pod of the workspace must be on one node (`podAffinity`). Going from none to some therefore restarts the workspace.
- Back at 0, their Deployment stays with no pod: the controller has no right to delete it.

### Rights and the cluster's API

The role holds in one namespace: workspaces, and get, list, create and patch on the four kinds it makes. No pods, no delete on what it makes, and of the Secrets `get` and `update` on the one
that [the sign-outs](auth.md#a-sign-out-at-the-provider) are kept in, which the chart makes so that nothing may create one. Two controllers add `create` on
leases, which cannot be limited to a name, and `get` and `update` on their own one. `cargo xtask deploy check` refuses a wider role.

`kube.rs` speaks to the API over `ureq`: a few calls on seven resources, which need no async runtime and no library for all of Kubernetes. The pod's token is read again each minute and after a
401. The trait `Kube` has an in-memory twin, `FakeKube`: the reconciler, the gateway and the election are tested with it. `--kube-api URL` runs the controller on your machine, over `kubectl
proxy`.

## Validation

| Check | Needs | Proves |
|---|---|---|
| `cargo xtask deploy check` | nothing; it is a test of the gate too | what is below |
| `cargo xtask deploy smoke` | nothing (Windows, Linux) | the program, started as the manifest says: sign-in, upload, a question, the pages, `/metrics`, the log, then a stop with an upload half sent |
| `cargo xtask deploy kind-smoke` | docker, kind, helm, kubectl | the image, the chart in a `restricted` namespace, the same live checks, a clean stop |
| `cargo xtask deploy controller-smoke` | the same | a workspace made, woken, stopped, deleted; the network rule, with a forged identity; the volume policies; two controllers and replicas, the leader killed; a reader held to a role, an embedded report; on three nodes (`--nodes`, 1 leaves it out), a shared volume and the leader's node cut off |

`deploy check` (`check.rs`) looks at:

- the YAML, the balance of the templates' braces, every `.Values` name against `values.yaml`, the charts' `appVersion` against the workspace's;
- every option against `serve_cmd.rs` and `controller_cmd.rs`; every `BICRAFT_…` name in `deploy/`, in this page and in `docs/server/` against the code;
- the choices of the two charts and of the manifests that protect: the pod's security, the single writer, the network closed, TLS and binding off by default, the role;
- the sizing rule, the temporary folder on disk, the grace of the stop;
- the ports, the probes and their scheme, the dashboard's queries against the metrics there are;
- the image: bases named by digest, an empty final base, a user that is a number, the entry point, the app and the licences inside.

**A new choice that protects gets its rule there**, and a test that breaks the file and sees the check complain (`manifest_drift_is_caught`, `controller_rbac_drift_is_caught`).

The two cluster checks run each night on GitHub ([checks.md](checks.md#kubernetes)). They need a network plugin that enforces policies, and remove the cluster, the images and the build cache
when they end (`--keep` leaves the first two): use a machine whose docker holds nothing else.

## What is left

- Never run on a managed cluster; several nodes and a shared volume, on three nodes of kind alone; the network rule is judged only where the cluster enforces it ([G432](../gaps-open.md#g432-several-controllers-and-read-replicas-away-from-a-one-node-test-cluster-2026-12-23)).
- The organization's authorities do not reach the controller's pods ([G636](../gaps-open.md#g636-a-company-proxy-that-must-be-named-and-the-systems-certificates-2026-12-24)).
- The image is neither signed nor scanned, and has no bill of materials ([security.md](security.md#the-supply-chain)).
