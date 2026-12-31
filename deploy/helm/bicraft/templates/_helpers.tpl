{{/* Names and labels. */}}
{{- define "bicraft.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{- define "bicraft.fullname" -}}
{{- if .Values.fullnameOverride -}}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- $name := default .Chart.Name .Values.nameOverride -}}
{{- if contains $name .Release.Name -}}
{{- .Release.Name | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" -}}
{{- end -}}
{{- end -}}
{{- end -}}

{{- define "bicraft.selectorLabels" -}}
app.kubernetes.io/name: {{ include "bicraft.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end -}}

{{- define "bicraft.labels" -}}
helm.sh/chart: {{ printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{ include "bicraft.selectorLabels" . }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
app.kubernetes.io/component: mcp-server
bicraft.dev/workspace: {{ .Values.workspace.id | quote }}
{{- end -}}

{{- define "bicraft.image" -}}
{{- $tag := default .Chart.AppVersion .Values.image.tag -}}
{{- if .Values.image.digest -}}
{{- printf "%s:%s@%s" .Values.image.repository $tag .Values.image.digest -}}
{{- else -}}
{{- printf "%s:%s" .Values.image.repository $tag -}}
{{- end -}}
{{- end -}}

{{- define "bicraft.serviceAccountName" -}}
{{- if .Values.serviceAccount.create -}}
{{- default (include "bicraft.fullname" .) .Values.serviceAccount.name -}}
{{- else -}}
{{- default "default" .Values.serviceAccount.name -}}
{{- end -}}
{{- end -}}

{{- define "bicraft.claimName" -}}
{{- default (printf "%s-workspace" (include "bicraft.fullname" .)) .Values.persistence.existingClaim -}}
{{- end -}}

{{/* The recovery journal: on, unless the server is read-only (it has no unsaved edits to journal). */}}
{{- define "bicraft.recovery" -}}
{{- if and .Values.recovery.enabled (not .Values.server.readOnly) -}}true{{- end -}}
{{- end -}}

{{/* The viewer's logins kept on a volume. */}}
{{- define "bicraft.logins" -}}
{{- if and .Values.viewer.enabled .Values.viewer.logins.enabled -}}true{{- end -}}
{{- end -}}

{{- define "bicraft.loginsClaimName" -}}
{{- default (printf "%s-logins" (include "bicraft.fullname" .)) .Values.viewer.logins.persistence.existingClaim -}}
{{- end -}}

{{- define "bicraft.recoveryClaimName" -}}
{{- default (printf "%s-recovery" (include "bicraft.fullname" .)) .Values.recovery.persistence.existingClaim -}}
{{- end -}}

{{- define "bicraft.authSecretName" -}}
{{- printf "%s-auth" (include "bicraft.fullname" .) -}}
{{- end -}}

{{/* The pod memory limit in MiB: BICRAFT_MEMORY_LIMIT, half of it and 256 MiB (docs/dev/memory-and-files.md). */}}
{{- define "bicraft.podMemoryMiB" -}}
{{- $limit := int .Values.model.memoryLimitMiB -}}
{{- if gt $limit 0 -}}
{{- add $limit (div $limit 2) 256 -}}
{{- else -}}
{{- 0 -}}
{{- end -}}
{{- end -}}

{{- define "bicraft.scanThreads" -}}
{{- if gt (int .Values.model.scanThreads) 0 -}}
{{- int .Values.model.scanThreads -}}
{{- else -}}
{{- int .Values.model.cpu -}}
{{- end -}}
{{- end -}}

{{- define "bicraft.aggThreads" -}}
{{- if gt (int .Values.model.aggThreads) 0 -}}
{{- int .Values.model.aggThreads -}}
{{- else -}}
{{- max 1 (div (int .Values.model.cpu) 4) -}}
{{- end -}}
{{- end -}}

{{/* The Host values the server answers: the Service's names, the ingress and route hosts, the
public URL's host (added by the server itself) and auth.allowedHosts. */}}
{{- define "bicraft.allowedHosts" -}}
{{- $svc := include "bicraft.fullname" . -}}
{{- $ns := .Release.Namespace -}}
{{- $port := toString .Values.service.port -}}
{{- $hosts := list -}}
{{- range $n := list $svc (printf "%s.%s" $svc $ns) (printf "%s.%s.svc" $svc $ns) (printf "%s.%s.svc.cluster.local" $svc $ns) -}}
{{- $hosts = append $hosts $n -}}
{{- $hosts = append $hosts (printf "%s:%s" $n $port) -}}
{{- end -}}
{{- if .Values.ingress.enabled -}}
{{- range .Values.ingress.hosts -}}
{{- $hosts = append $hosts . -}}
{{- end -}}
{{- end -}}
{{- if .Values.httpRoute.enabled -}}
{{- range .Values.httpRoute.hostnames -}}
{{- $hosts = append $hosts . -}}
{{- end -}}
{{- end -}}
{{- range .Values.auth.allowedHosts -}}
{{- $hosts = append $hosts . -}}
{{- end -}}
{{- join "," (uniq $hosts) -}}
{{- end -}}

{{/* Refuse configurations `bicraft-cli serve` would refuse at start, before anything is created. */}}
{{- define "bicraft.validate" -}}
{{- if not (regexMatch "^[A-Za-z0-9_-][A-Za-z0-9._-]{0,63}$" .Values.workspace.id) -}}
{{- fail "workspace.id must be 1 to 64 of [A-Za-z0-9._-] and must not start with a dot" -}}
{{- end -}}
{{- $a := .Values.auth -}}
{{- $tokens := or $a.apiTokens.existingSecret $a.apiTokens.tokensJson -}}
{{- $config := or $a.config.existingSecret $a.config.json -}}
{{- if not (or $tokens $config $a.oidc.issuers $a.trustedProxy.cidrs) -}}
{{- fail "bicraft listens on every interface of the pod and needs authentication: set auth.apiTokens, auth.oidc.issuers, auth.trustedProxy.cidrs or auth.config (docs/server/auth.md)" -}}
{{- end -}}
{{- if and (not $a.grants) (not $a.readerGrants) (not $a.ownerGrants) (not $config) -}}
{{- fail "auth.grants and auth.readerGrants are empty: without a grant every workspace is closed (e.g. token:ci=*)" -}}
{{- end -}}
{{- if and .Values.databricks.enabled (not .Values.databricks.existingSecret) -}}
{{- fail "databricks.enabled needs databricks.existingSecret (the token's Secret)" -}}
{{- end -}}
{{- if and .Values.viewer.control.enabled (not .Values.viewer.enabled) -}}
{{- fail "viewer.control.enabled needs the viewer (viewer.enabled)" -}}
{{- end -}}
{{- if and .Values.viewer.control.enabled (not .Values.viewer.control.existingSecret) -}}
{{- fail "viewer.control.enabled needs viewer.control.existingSecret (the control token's Secret, at least 32 characters)" -}}
{{- end -}}
{{- if and .Values.recovery.enabled (not (hasPrefix "/" (toString .Values.recovery.mountPath))) -}}
{{- fail "recovery.mountPath must be an absolute path" -}}
{{- end -}}
{{- if and .Values.recovery.enabled (hasPrefix (printf "%s/" (trimSuffix "/" .Values.workspace.root)) (printf "%s/" (trimSuffix "/" .Values.recovery.mountPath))) -}}
{{- fail "recovery.mountPath must be outside workspace.root (journals hold users' edits; workspace files are listed and downloaded)" -}}
{{- end -}}
{{- if include "bicraft.logins" . -}}
{{- $dir := toString .Values.viewer.logins.mountPath -}}
{{- if not (hasPrefix "/" $dir) -}}
{{- fail "viewer.logins.mountPath must be an absolute path" -}}
{{- end -}}
{{- if hasPrefix (printf "%s/" (trimSuffix "/" .Values.workspace.root)) (printf "%s/" (trimSuffix "/" $dir)) -}}
{{- fail "viewer.logins.mountPath must be outside workspace.root (workspace files are listed and downloaded)" -}}
{{- end -}}
{{- if and (gt (int .Values.replicaCount) 1) (not (has "ReadWriteMany" .Values.viewer.logins.persistence.accessModes)) -}}
{{- fail "viewer.logins.enabled with replicaCount above 1 needs viewer.logins.persistence.accessModes [ReadWriteMany]: every pod writes the shared list of logins" -}}
{{- end -}}
{{- end -}}
{{- if lt (int .Values.replicaCount) 1 -}}
{{- fail "replicaCount must be at least 1" -}}
{{- end -}}
{{- if and (gt (int .Values.replicaCount) 1) (not .Values.server.readOnly) -}}
{{- fail "replicaCount above 1 needs server.readOnly: a writable workspace is one pod with the Recreate strategy (never two sessions saving the same files)" -}}
{{- end -}}
{{- if and .Values.podDisruptionBudget.enabled (or (not .Values.server.readOnly) (lt (int .Values.replicaCount) 2)) -}}
{{- fail "podDisruptionBudget.enabled needs server.readOnly and replicaCount above 1 (one writable pod cannot keep a pod available while it is drained)" -}}
{{- end -}}
{{- if and .Values.server.readOnly .Values.recovery.allowAutosave -}}
{{- fail "recovery.allowAutosave cannot go with server.readOnly (a read-only server never saves)" -}}
{{- end -}}
{{- if and .Values.server.readOnly .Values.viewer.control.enabled -}}
{{- fail "viewer.control.enabled cannot go with server.readOnly (the control channel needs editor access, which a read-only server gives no one)" -}}
{{- end -}}
{{- if lt (int .Values.model.cpu) 1 -}}
{{- fail "model.cpu must be a whole number of cores, at least 1" -}}
{{- end -}}
{{- $ca := .Values.tls.clientCa -}}
{{- if and $ca.secretName $ca.configMapName -}}
{{- fail "tls.clientCa: set secretName or configMapName, not both" -}}
{{- end -}}
{{- if and (or $ca.secretName $ca.configMapName) (not .Values.tls.secretName) -}}
{{- fail "tls.clientCa needs tls.secretName (client certificates are asked for on the server's own TLS)" -}}
{{- end -}}
{{- $crl := .Values.tls.clientCrl -}}
{{- if and $crl.secretName $crl.configMapName -}}
{{- fail "tls.clientCrl: set secretName or configMapName, not both" -}}
{{- end -}}
{{- if and (or $crl.secretName $crl.configMapName) (not (or $ca.secretName $ca.configMapName)) -}}
{{- fail "tls.clientCrl needs tls.clientCa (the CA whose revoked client certificates it lists)" -}}
{{- end -}}
{{- $ocsp := toString (.Values.tls.clientOcsp | default "") -}}
{{- if and $ocsp (not (has $ocsp (list "off" "false" "prefer" "require"))) -}}
{{- fail "tls.clientOcsp must be prefer, require, off or empty" -}}
{{- end -}}
{{- if and (has $ocsp (list "prefer" "require")) (not (or $ca.secretName $ca.configMapName)) -}}
{{- fail "tls.clientOcsp needs tls.clientCa (the CA whose client certificates it checks)" -}}
{{- end -}}
{{- if and .Values.tls.requireClientCert (not (or $ca.secretName $ca.configMapName)) -}}
{{- fail "tls.requireClientCert needs tls.clientCa (the CA a client's certificate must chain to)" -}}
{{- end -}}
{{- if and .Values.tls.requireClientCert (not .Values.metrics.enabled) -}}
{{- fail "tls.requireClientCert needs metrics.enabled: the probes present no client certificate, so they use the metrics port" -}}
{{- end -}}
{{- if and $a.requireBoundTokens (not $config) (not $a.oidc.issuers) -}}
{{- fail "auth.requireBoundTokens applies to OIDC access tokens: set auth.oidc.issuers (or auth.config)" -}}
{{- end -}}
{{- if and $a.requireBoundTokens (not $config) (not (or $ca.secretName $ca.configMapName $a.trustedProxy.cidrs)) -}}
{{- fail "auth.requireBoundTokens needs a source of client certificates: tls.clientCa or auth.trustedProxy.cidrs (or auth.config)" -}}
{{- end -}}
{{- end -}}

{{/*
The variables of the network's proxy and of the organization's authorities (`network`; docs/dev/proxy.md), as a
list of EnvVar objects: {"env": [...]}. The authorities' file is mounted by the pod's own template.
*/}}
{{- define "bicraft.proxyEnv" -}}
{{- $p := .Values.network.proxy -}}
{{- if and $p.existingSecret (not $p.url) -}}
{{- fail "network.proxy.existingSecret needs network.proxy.url" -}}
{{- end -}}
{{- if regexMatch "^[^/]*//[^/]*@" (toString $p.url) -}}
{{- fail "network.proxy.url holds a user or a password: put them in network.proxy.existingSecret" -}}
{{- end -}}
{{- $env := list -}}
{{- with $p.url -}}
{{- $env = append $env (dict "name" "BICRAFT_PROXY" "value" (toString .)) -}}
{{- $env = append $env (dict "name" "BICRAFT_NO_PROXY" "value" (join "," $p.noProxy)) -}}
{{- end -}}
{{- with $p.existingSecret -}}
{{- $env = append $env (dict "name" "BICRAFT_PROXY_USER" "valueFrom" (dict "secretKeyRef" (dict "name" . "key" $p.userKey))) -}}
{{- $env = append $env (dict "name" "BICRAFT_PROXY_PASSWORD" "valueFrom" (dict "secretKeyRef" (dict "name" . "key" $p.passwordKey))) -}}
{{- end -}}
{{- dict "env" $env | toJson -}}
{{- end }}

{{/* The volume of the organization's authorities, when one is named (network.ca). */}}
{{- define "bicraft.networkCa" -}}
{{- $ca := .Values.network.ca -}}
{{- if and $ca.secretName $ca.configMapName -}}
{{- fail "network.ca: secretName or configMapName, not both" -}}
{{- end -}}
{{- if or $ca.secretName $ca.configMapName -}}true{{- end -}}
{{- end }}
