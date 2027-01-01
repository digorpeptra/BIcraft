# The values of the charts

What each value of `deploy/helm/bicraft` sets, then those of `deploy/helm/bicraft-controller`. A value that stands for an option of the
server names it: what the option does is in [every setting](settings.md). `0` or an empty text means the server's own default.

## One workspace

| Value | Default | Sets |
|---|---|---|
| `image.repository`, `.tag`, `.digest`, `.pullPolicy` | `bicraft`, the chart's version, none, `IfNotPresent` | the image; a digest pins it |
| `imagePullSecrets` | none | the Secrets to fetch it with |
| `workspace.id` | `main` | the workspace, in the address and as a folder |
| `workspace.root` | `/srv/bicraft` | `--root` |
| `persistence.existingClaim`, `.storageClass`, `.accessModes`, `.size`, `.annotations` | none, the cluster's, `ReadWriteOnce`, `20Gi`, none | the volume of the reports |
| `persistence.keep` | `true` | the volume outlives the release |
| `model.memoryLimitMiB` | `1152` | `BICRAFT_MEMORY_LIMIT`; the pod gets it, half of it and 256 MB |
| `model.memoryBudgetMiB`, `.memoryRequestMiB` | `0` | `BICRAFT_MEMORY_BUDGET`; the memory asked of the cluster (0: the pod's limit) |
| `model.cpu`, `.cpuRequest` | `2`, the same | whole processors |
| `model.scanThreads`, `.aggThreads`, `.aggregations` | `0`, `0`, `true` | `BICRAFT_SCAN_THREADS`, `BICRAFT_AGG_THREADS`, `BICRAFT_AGGREGATIONS` |
| `spill.sizeLimit` | `20Gi` | the temporary folder, on disk |
| `replicaCount` | `1` | pods; more than one needs `server.readOnly` |
| `podDisruptionBudget.enabled`, `.minAvailable` | `false`, `1` | how many of them must stay |
| `server.readOnly` | `false` | `--read-only`, and the volume mounted read-only |
| `server.port` | `7878` | the port |
| `server.shutdownGraceSeconds`, `.terminationGraceMarginSeconds` | `30`, `5` | `--shutdown-grace`, and what the cluster adds before it kills the pod |
| `server.maxUploadBytes`, `.maxBodyBytes`, `.queue` | `4G`, `0`, `0` | `--max-upload-bytes`, `--max-body-bytes`, `--queue` |
| `server.maxConcurrentReads` | `0` | `--max-concurrent-reads` |
| `server.maxWaitingReads` | `0` | `--max-waiting-reads` |
| `server.maxConnections`, `.maxConnectionsPerAddress` | `0` | `--max-connections`, `--max-connections-per-address`: behind an ingress the second caps everybody |
| `server.idleTimeoutSeconds`, `.readyMemoryPercent` | `0`: off | `--idle-timeout`, `--ready-memory-percent` |
| `server.maxDaxTimeoutSeconds`, `.maxBatch`, `.maxCommandSeconds`, `.maxRefreshSeconds` | `0` | `--max-dax-timeout`, `--max-batch`, `--max-command-time`, `--max-refresh-time` |
| `server.workspaceQuota` | none | `--workspace-quota`; below `persistence.size` by your largest file |
| `server.rateLimit`, `.authFailureLimit` | none: off | `--rate-limit`, `--auth-failure-limit` |
| `server.localOffset` | UTC | `--local-offset` |
| `server.language` | English | `--lang`: a report's words for a reader whose browser gives no language BIcraft has |
| `server.allowedOrigins` | none | `--allow-origin` |
| `server.extraArgs`, `.extraEnv` | none | any other option or variable |
| `viewer.enabled` | `true` | `false`: `--no-viewer` |
| `viewer.copies`, `.maxViews` | `1`, `256` | `--viewer-copies`, `--max-viewers` |
| `viewer.documentViews.perUser`, `.perWorkspace`, `.idleSeconds` | `0` | `--max-views-per-user`, `--max-views`, `--view-idle` |
| `viewer.logins.enabled`, `.mountPath`, `.persistence.*` | `false`, `/var/lib/bicraft/logins`, `100Mi` | `--viewer-logins-dir`, on a volume of its own; with several pods, `persistence.accessModes` is `[ReadWriteMany]` |
| `viewer.control.enabled`, `.existingSecret`, `.key` | `false`, none, `token` | `--viewer-control`, its secret text from a Secret |
| `viewer.embed.origins` | none | `BICRAFT_EMBED_ORIGINS` |
| `viewer.embed.existingSecret`, `.key` | none, `secret` | `BICRAFT_EMBED_SECRET_FILE` |
| `recovery.enabled`, `.mountPath`, `.persistence.*` | `true`, `/var/lib/bicraft/recovery`, `1Gi` | `--recovery-dir`, on a volume of its own |
| `recovery.allowAutosave` | `false` | `--allow-autosave` |
| `metrics.enabled`, `.port`, `.host` | `true`, `9090`, the pod's address | `--metrics-listen` |
| `metrics.workspaceLabel`, `.tls` | `false` | `--metrics-workspace-label`, `--metrics-tls` |
| `metrics.podAnnotations`, `.scrapeFrom` | `true`, any pod | the marks Prometheus looks for; who may read the port |
| `metrics.serviceMonitor.enabled`, `.interval`, `.scrapeTimeout`, `.labels`, `.tlsConfig` | `false`, `30s`, `10s` | for the Prometheus Operator |
| `logging.format` | `json` | `BICRAFT_LOG_FORMAT` |
| `tls.secretName` | none: plain HTTP | `--tls-cert`, `--tls-key` from a `kubernetes.io/tls` Secret; the ingress must then reach the pod over HTTPS |
| `tls.clientCa`, `tls.clientCrl`: `.secretName` or `.configMapName`, `.key` | none, `ca.crt`, `ca.crl` | `--tls-client-ca`, `--tls-client-crl` |
| `tls.clientOcsp` | none | `--tls-client-ocsp`; the pod must be let out to the authority |
| `tls.requireClientCert` | `false` | `--tls-require-client-cert`; needs `metrics.enabled`, whose port then answers the cluster's probes |
| `auth.publicUrl`, `.allowedHosts` | none | `BICRAFT_PUBLIC_URL`, `BICRAFT_ALLOWED_HOSTS` |
| `auth.grants`, `.readerGrants`, `.ownerGrants` | none; one is needed | `BICRAFT_AUTH_GRANTS`, `BICRAFT_AUTH_READER_GRANTS`, `BICRAFT_AUTH_OWNER_GRANTS` |
| `auth.apiTokens.existingSecret`, `.key`, `.tokensJson` | none, `tokens.json`, none | `BICRAFT_API_TOKENS_FILE` |
| `auth.oidc.issuers`, `.audiences`, `.scopes` | none | `BICRAFT_OIDC_ISSUERS`, `BICRAFT_OIDC_AUDIENCES`, `BICRAFT_OIDC_SCOPES` |
| `auth.trustedProxy.cidrs`, `.userHeader`, `.emailHeader`, `.groupsHeader`, `.certHeader` | none | `BICRAFT_TRUSTED_PROXIES`, `--proxy-user-header` and the like, `--proxy-cert-header` |
| `auth.requireBoundTokens` | `false` | `--require-bound-tokens` |
| `auth.config.existingSecret`, `.key`, `.json`, `.ca`, `.caKey` | none, `auth.json` | `BICRAFT_AUTH_CONFIG`, and the authority of a provider of your own |
| `network.proxy.url`, `.noProxy`, `.existingSecret`, `.userKey`, `.passwordKey`, `.resolves` | none, `.svc` and `.cluster.local` | `BICRAFT_PROXY`, `BICRAFT_NO_PROXY`, its sign-in from a Secret, `--proxy-resolves` |
| `network.ca.configMapName` or `.secretName`, `.key` | none, `ca.crt` | `BICRAFT_CA_FILE` |
| `databricks.enabled`, `.existingSecret`, `.key` | `false`, none, `token` | `BICRAFT_SERVER_NETWORK` and `BICRAFT_DATABRICKS_TOKEN` |
| `service.type`, `.port`, `.annotations` | `ClusterIP`, `7878` | the Service |
| `ingress.enabled`, `.className`, `.annotations`, `.hosts`, `.tls` | `false`; bodies of 4 GB, nothing buffered, 660 s | an Ingress, set for ingress-nginx |
| `httpRoute.enabled`, `.parentRefs`, `.hostnames`, `.timeout`, `.annotations` | `false`, `660s` | a route of the Gateway API |
| `networkPolicy.enabled`, `.ingressFrom` | `true`, any pod | who may reach the port |
| `networkPolicy.egressCidrs`, `.egressPorts` | none, `443` | where the pod may go, besides the names' server |
| `networkPolicy.dns`, `networkPolicy.cilium.enabled`, `.fqdns` | kube-dns, `false` | where that server is; ways out by name, with Cilium |
| `serviceAccount.create`, `.name`, `.annotations` | `false` | an account; its token is never mounted |
| `podSecurityContext.runAsUser`, `.runAsGroup`, `.fsGroup` | `65532` | who the pod runs as |
| `probes.liveness.*`, `probes.readiness.*` | 6 failures 10 s apart, 2 failures 5 s apart | the cluster's checks |
| `podAnnotations`, `podLabels`, `nodeSelector`, `tolerations`, `affinity`, `priorityClassName` | none | where the pod goes |

## The controller

`auth`, `network`, `image`, `service`, `ingress` and `httpRoute` are as above, but: no `auth.ownerGrants`; no
`network.proxy.resolves`; `auth.requireBoundTokens` needs `auth.oidc.issuers` and `auth.trustedProxy.cidrs`; `network.ca` is
also given to the workspaces' pods.

| Value | Default | Sets |
|---|---|---|
| `crd.install`, `.group`, `.keep` | `true`, `bicraft.dev`, `true` | the kind of object that describes a workspace; one for the whole cluster |
| `controller.admins` | none | who may make and delete workspaces (`token:admin`) |
| `controller.replicas` | `1` | above 1, one leads and the others wait; needs `workspaces.gatewayTrustedCidrs` |
| `controller.port`, `.intervalSeconds`, `.shutdownGraceSeconds`, `.terminationGraceMarginSeconds` | `7878`, `5`, `30`, `5` | its port, how often it looks, its stop |
| `controller.maxConnections`, `.maxConnectionsPerAddress` | 512, 64 | `--max-connections`, `--max-connections-per-address`: what it serves at once; behind an ingress the second is for all readers together, their open pages apart |
| `metrics.enabled`, `.port`, `.podAnnotations`, `.scrapeFrom` | `false`, `9090`, `true`, any pod | [the figures](monitoring.md#the-controller) of the controller and of its pods |
| `controller.resources`, `.extraArgs`, `.extraEnv` | 1 processor and 256 MB at most | its pod |
| `workspaces.classes`, `.defaultClass` | below, `small` | the sizes a workspace may ask for |
| `workspaces.defaultIdleTimeoutSeconds` | `900` | when an unused workspace stops; `0`: never |
| `workspaces.defaultReclaimPolicy`, `.storageClass` | `Retain`, the cluster's | whether the volume outlives the workspace, and its kind |
| `workspaces.egressProfiles` | none | `{name: {cidrs, ports, allowNetwork, databricksSecret: {name, key}}}`: the ways out a workspace may ask for |
| `workspaces.gatewayTrustedCidrs` | the controller's own address | the addresses whose word on who calls the pods believe |
| `workspaces.maxReadReplicas` | `4` | the most reading pods of a workspace |
| `workspaces.wakeTimeoutSeconds`, `.networkPolicy` | `180`, `true` | how long a request waits for a pod to start; the pods closed to all but the controller |
| `workspaces.pod.shutdownGraceSeconds`, `.maxUploadBytes`, `.allowedOrigins`, `.extraArgs`, `.extraEnv` | `30`, `4G`, none | as `server.*` above |
| `workspaces.pod.nodeSelector`, `.tolerations`, `.priorityClassName`, `.annotations` | none | where these pods go |
| `workspaces.pod.maxViewsPerUser`, `.maxViews`, `.viewIdleSeconds` | `0` | as `viewer.documentViews.*` |
| `workspaces.pod.workspaceQuota` | none | the most disk for each; a workspace may ask for less |
| `workspaces.pod.allowAutosave`, `.localOffset`, `.language` | `false`, UTC, English | `--allow-autosave`, `--local-offset`, `--lang` |
| `workspaces.pod.viewerLogins` | `false` | `--viewer-logins-dir`, on the recovery volume: turn it on with `embed`, or a stop forgets which tokens were ended |
| `workspaces.pod.viewerControl.existingSecret`, `.key` | none, `token` | `--viewer-control`, for all workspaces |
| `workspaces.pod.embed.origins`, `.existingSecret`, `.key` | none, none, `secret` | as `viewer.embed` |
| `workspaces.recovery.enabled`, `.volumeSize`, `.storageClass` | `true`, `1Gi`, the workspace's | `--recovery-dir`, on a volume for each |
| `networkPolicy.enabled`, `.ingressFrom`, `.apiServer.cidrs`, `.apiServer.ports`, `.dns`, `.egressCidrs`, `.egressPorts` | `true`, any pod, any address, `443` and `6443`, kube-dns, none, `443` | the controller's own rules |
| `podSecurityContext.*`, `probes.*`, `podAnnotations` and the rest | as above | the controller's own pod |

| Class | `memoryLimitMiB` | `cpu` | `spillSize` | `volumeSize` | `maxVolumeSize` |
|---|---|---|---|---|---|
| `small` | 320 | 1 | 2Gi | 2Gi | 10Gi |
| `medium` | 1152 | 2 | 10Gi | 10Gi | 50Gi |
| `large` | 5280 | 8 | 40Gi | 50Gi | 500Gi |

A class may also give `memoryBudgetMiB`, `memoryRequestMiB`, `cpuRequest` and `aggregations`.
