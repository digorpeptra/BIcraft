# A company's proxy and its certificates: how

How to name the proxy and the certificates, and in which order the settings count: [work behind a company's proxy](../guide/proxy.md). What this page was before:
[the history](../history/proxy.md).

| Part | Where |
|---|---|
| which proxy, and what goes past it | `crates/env/src/proxy.rs` |
| the certificates, and the client every request takes | `crates/env/src/authority.rs`, `crates/env/src/authority/route.rs` |
| the proxy of Windows' and macOS's settings | `crates/env/src/system_proxy.rs` |
| what a proxy asks for, SOCKS 5 | `crates/env/src/authority/sign_in.rs`, `crates/env/src/authority/socks.rs` |
| the server's rule on addresses | `crates/data/src/reach.rs` |
| the command `source.proxy` | `crates/engine/src/network.rs` |

**Sources.** curl's manual (*ENVIRONMENT*, `--proxy`, `--noproxy`) and *Everything curl*, "Proxy environment
variables", for the variables; RFC 9110 §9.3.6 (`CONNECT`), RFC 9112 §3.2.2 (absolute form), RFC 7617 (Basic), RFC 7616
(Digest), [MS-NLMP] and [MS-NTHT] (NTLM), RFC 1928 and 1929 (SOCKS 5).

## Which proxy

- **The variables are read as curl reads them**: `https_proxy` for `https` addresses, `http_proxy` for `http` ones, else `all_proxy`; in lower case first, then in upper case. An address may hold the user and
  the password, percent-encoded. Without a scheme it is `http`; without a port, 1080 (443 for `https`).
- **`BICRAFT_PROXY_USER` and `BICRAFT_PROXY_PASSWORD`** serve whichever variable names the proxy.
- **A setting that cannot be read** (a SOCKS 4 proxy, a port that is not a number) is an error of every request, which names it, and stops a
  server at its start. It is never passed over.
- **This machine's own addresses** (`localhost`, loopback) never go to a proxy, unlike curl's: the proxy would look on
  its own machine.
- **`HTTP_PROXY` in upper case** is read too, which curl does not do: it is left out only in a CGI program, where a
  request's header could set it.
- **The app's setting is also the command line's** (`bicraft-cli`, `bicraft-cli mcp`), not a server's nor the
  controller's, which are their operator's.

**The system's own setting** comes last, for the app and the command line: `bicraft_env::system_proxy`, which `follow_saved` turns
on. On Windows it is `ProxyEnable`, `ProxyServer` and `ProxyOverride` of the Internet Settings, the user's, else the machine's; on
macOS, what `scutil --proxy` prints. It is read again after 30 seconds, since a laptop changes its network. A port left out is 80 there. The
hosts to leave out may hold a `*` anywhere, and `<local>` stands for the names without a dot. Windows' `socks=` is SOCKS 4, left out. `BICRAFT_PROXY_USER`
and `NO_PROXY` count with it. A configuration script (`AutoConfigURL`, or macOS's automatic configuration) is JavaScript, which is not
run: `system_proxy::script` gives the words added to the error of a connection that failed without a proxy. Parsers are tested on every
system; the two readings were not run on a company's computer.

## What goes through it

Every web request: the connectors over HTTP, web pages, storage, the sign-ins to sources, a server's requests to OIDC
issuers, the app's and `bicraft-cli ui`'s to a server, the controller's `--kube-api`. An `https` address takes a tunnel
(`CONNECT`), so the proxy sees the host only, unless it opens TLS; an `http` one is asked for in absolute form.

**Databases do not.** PostgreSQL, MySQL, SQL Server, Oracle, Db2, SAP HANA, Exasol, Netezza, Active Directory and
Spark over Thrift speak protocols of their own, which an HTTP proxy does not carry. BIcraft connects to them directly;
when that fails and a proxy is named for the host, the error says that the proxy does not carry them. The controller
reaches the Kubernetes API of its own cluster directly too, and a server the OCSP responders of its clients' certificates
(`--tls-client-ocsp`).

## The sign-in

The app keeps the address, the hosts and the sign-in as one record where the sign-ins to sources are
([sign-in.md](sign-in.md#where-sign-ins-are-kept)). A server takes them from
its environment: `--proxy` refuses a user or a password, which the machine's other users could read. The password is sent
to the proxy alone, and is in no answer, log or error. A new address never gets the password of another one.

**What the proxy asks for.** The first request carries the user name and the password in Basic. A proxy that answers 407 without offering Basic is answered in Digest (MD5, SHA-256 or
SHA-512/256, with `qop=auth` or without `qop`), or else in NTLM version 2, whose three messages go over one connection; `DOMAIN\user` names the domain. What it wants is remembered while the
program runs. When Basic was offered and the password refused, no other way is tried: a few wrong tries can close an account. An `http` request goes again whole, its body included up to 8 MB.
Kerberos (`Negotiate` alone) is refused by name.

**SOCKS 5**: `socks5://`, whose names this machine finds, or `socks5h://`, when the proxy does; without a sign-in, or with a user name and a password, which go in clear over the network, as its
RFC says. The connection serves `http` and `https`; databases still do not go through it.

## On a server

A server's connectors do not connect to the machine that serves, its link or its cloud's metadata service
([server-mode.md](server-mode.md#where-the-connectors-connect)). A proxy would look a name up by itself, out of
that rule's sight. So:

- the server resolves the name, checks its addresses, and asks the proxy for **the address it checked** (a tunnel, for
  `http` too): the proxy does not look the name up again, so it cannot find another place;
- a name the server cannot resolve is refused, since nothing says where it leads.

Some networks need the name to reach the proxy: only the proxy resolves outside names, it filters by name, or it opens
tunnels to port 443 only while a source is on `http`. `--proxy-resolves` sends the names. **Use it only with a proxy that
itself refuses its own machine, link-local addresses and its cloud's metadata service**: the server still refuses every
address and name it can tell, but not a name that only the proxy resolves.

The proxy's own address is the operator's: it may be on the same machine.

## Certificates

BIcraft trusts the bundled Mozilla roots, **the system's certificate store**, and the file `BICRAFT_CA_FILE` names
([auth.md](auth.md#an-organizations-own-authority)).

- **The store** is Windows' and macOS's, and OpenSSL's files elsewhere (or those of `SSL_CERT_FILE` and `SSL_CERT_DIR`).
  It is read once, when the first client is made, by a server too; `BICRAFT_SYSTEM_CERTIFICATES=0` leaves it out. The container image holds none.
- **A server that signed its certificate itself** (PostgreSQL as Debian installs it) is refused with a message of its own.
  Its file, named in `BICRAFT_CA_FILE` or in the connector's own variable, is accepted for the host it names and while it is valid, also when it is
  marked as an authority's, as `openssl req -x509` marks it (from a file only, in that case).

## In Kubernetes

Both charts have `network` values ([kubernetes.md](kubernetes.md)): `network.proxy.url`, `noProxy` (`.svc` and `.cluster.local` by
default), `existingSecret` for the sign-in, and `network.ca` for the authorities, a ConfigMap or a Secret. The bicraft
chart also has `network.proxy.resolves`. The NetworkPolicy has to let the pod out to the proxy's address and port
(`networkPolicy.egressCidrs`, `egressPorts`). The controller's chart gives the proxy and the
authorities to its workspace pods too, their read replicas included.

## Tests

`apps/bicraft-cli/tests/own_authority.rs` runs every client of the workspace behind a proxy that wants a sign-in and knows a
host this machine does not, and with the authority in the system's store; `crates/mcp/tests/http_reach.rs` checks what a server's
proxy is asked for. What was tried with real proxies is in the gap
([G636](../gaps-open.md#g636-a-company-proxy-that-must-be-named-and-the-systems-certificates-2026-12-24)).
