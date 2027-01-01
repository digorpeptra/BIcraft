# The workspace controller

On Kubernetes, one installation that makes workspaces when you ask, starts each at its first request, stops it when nobody uses it, and
is the only door to all of them. For one or two workspaces that always run, [the simple chart](kubernetes.md) is enough.

- [Install](#install)
- [Make a workspace](#make-a-workspace)
- [What happens to a request](#what-happens-to-a-request)
- [Rights](#rights)
- [Several pods for readers](#several-pods-for-readers)
- [Two controllers](#two-controllers)
- [Delete a workspace](#delete-a-workspace)
- [What protects the workspaces](#what-protects-the-workspaces)
- [Limits](#limits)

## Install

With [the image](kubernetes.md#the-image) in your registry, and `tokens.json` holding the entries of an administrator and of an agent:

```sh
kubectl create namespace bi
kubectl -n bi create secret generic bicraft-tokens --from-file=tokens.json
helm install bi deploy/helm/bicraft-controller -n bi \
  --set image.repository=registry.example.com/bicraft --set image.tag=local \
  --set auth.apiTokens.existingSecret=bicraft-tokens \
  --set 'controller.admins={token:admin}' \
  --set auth.publicUrl=https://bi.example.com --set ingress.enabled=true --set 'ingress.hosts={bi.example.com}'
```

One cluster shares the description of what a workspace is (its CRD): for a second installation, set `crd.install=false`.
[Every value](kubernetes-values.md#the-controller).

## Make a workspace

As an administrator, over HTTP:

```sh
curl -H "Authorization: Bearer $ADMIN" -H 'Content-Type: application/json' \
  -d '{"name": "sales", "sizeClass": "medium", "grants": ["token:agent"]}' https://bi.example.com/api/v1/workspaces
```

or as an object of the cluster, which suits a repository of settings:

```yaml
apiVersion: bicraft.dev/v1alpha1
kind: BicraftWorkspace
metadata:
  name: sales                            # 40 characters at most: small letters, digits, hyphens
spec:
  sizeClass: medium                      # one of workspaces.classes
  volume: {size: 20Gi, reclaimPolicy: Retain, quota: 16Gi}
  idleTimeoutSeconds: 900                # 0: never stopped
  grants: ["token:agent", "group:bi-team"]
  readers:
    - group:bi-viewers                   # sees every row
    - subject: group:west                # held to roles of the model
      modelRoles: [West]
      customData: "7"
  egress: []                             # names of workspaces.egressProfiles
  readReplicas: 0
```

`kubectl get bws` lists them with their state: `Idle`, `Starting`, `Running` or `Failed`, and why. The agent then uses
`https://bi.example.com/w/sales/mcp`, a person `https://bi.example.com/w/sales/view/`.

| Request | Who | Does |
|---|---|---|
| `GET /api/v1/workspaces`, `GET /api/v1/workspaces/sales` | whoever may open them | lists them, tells of one |
| `POST /api/v1/workspaces` | administrators | makes one |
| `POST /api/v1/workspaces/sales/wake` | whoever may open it | starts it, answers when it is ready |
| `POST /api/v1/workspaces/sales/stop` | administrators, editors | stops it; unsaved work is not in the files, but offered again from its recovery volume |
| `DELETE /api/v1/workspaces/sales` | administrators | deletes it |

## What happens to a request

1. The controller signs the caller in, as [the server does](auth.md), and looks at their rights. A workspace they may not open answers
   as one that does not exist, and **does not start**.
2. If the workspace sleeps, it starts, and the request waits, 180 s at most.
3. The request goes to the workspace's pod, with who asks and with what right. The caller's token does not go further.
4. After `idleTimeoutSeconds` without a request or an open page, the workspace stops. **Nothing is saved for anyone.**

People sign in at the controller: put a [sign-in proxy](identity-providers.md#a-sign-in-proxy) in front of it. The one-time link of a
[single server](auth.md#in-a-browser) does not work through it.

## Rights

- `auth.grants`, `auth.readerGrants` and `auth.ownerGrants` of the chart hold for every workspace; `grants` and `readers` for one. The higher right counts.
- An entry of `readers` written as an object **must name roles**. Without, or with a field misspelt, the workspace is `Failed` and closed
  to the people it names: never a reader who sees everything by mistake.
- A change holds from the next request, for pages already open too.
- A reader is not told who else may open the workspace.

## Several pods for readers

`readReplicas: 2` starts two reading pods beside the workspace's own. Readers go to them, editors and [embedded reports](embedding.md) to
the first. On a volume of the usual kind (`ReadWriteOnce`) all must fit on one node; `volume.accessMode: ReadWriteMany` spreads them,
and cannot be changed later. Going from none to some restarts the workspace.

## Two controllers

```sh
helm upgrade --install bi deploy/helm/bicraft-controller -n bi -f my-values.yaml \
  --set controller.replicas=2 --set 'workspaces.gatewayTrustedCidrs={10.244.0.0/16}'
```

One works, the other waits, and takes over in about 2 s when the first is stopped, within 17 s when it dies. Workspaces go on running.

- `workspaces.gatewayTrustedCidrs` is the range of your pods. The workspaces then believe any address in it on who calls: **the cluster
  must enforce network policies**, or another pod could pretend to be the controller. Without that, stay with one.
- The one that waits is never "ready": `kubectl rollout status` does not end, and an alert on it is not a fault.

## Delete a workspace

With the request above, or `kubectl delete bws sales`. Its volume stays with `reclaimPolicy: Retain`, the default, and a workspace made
again under the same name finds its reports; with `Delete` they go too.

## What protects the workspaces

- Each has its own pod, volume, memory and network rule. Its pod lets in the controller alone, and believes no one else on who calls.
- A reader held to roles is only sent to a pod that says it applies them: during an upgrade they may be told to wait.
- The controller may make and change workspaces, their pods, volumes and rules in its own namespace. It cannot read pods, nor any
  Secret but the one it keeps the sign-outs in, and has no right on the rest of the cluster.
- Somebody signed out at your identity provider [stays out](identity-providers.md#when-someone-signs-out), also when the controller
  restarts or another one takes over.
- The first request that starts a workspace is always one of somebody who may open it, or carries a checked embed token.

## Limits

- One controller serves at a time: all uploads and pages go through it, 512 connections at once. An ingress is one address for it,
  which may have 64, the open pages not counted: raise `controller.maxConnectionsPerAddress` for many readers.
- Tried with tens of workspaces in mind, on a cluster of one node; not on a cloud's.
- A workspace's own Databricks token comes from an `egressProfiles` entry; there is one secret for all for the
  [agents that drive windows](../agents/mcp.md#an-agent-and-the-window).

Its design, and what the tests prove: [the note for developers](../dev/kubernetes.md#the-controller).
