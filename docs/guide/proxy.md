# Work behind a company's proxy

In many companies a program reaches the internet only through a proxy, which may also sign the connections with the
company's own certificate. This page says how to tell BIcraft about both.

## Name the proxy

Often there is nothing to do: BIcraft reads the variables that other programs read, `https_proxy`, `http_proxy`,
`all_proxy` and `no_proxy`, and then the proxy set in Windows' or macOS's own settings.

Otherwise, in the app, **File › Options and settings › Options › Network**, and click
**Set the proxy…**. Type the address, such as `http://proxy.example.com:8080`, the hosts to reach without it, and a
user and a password if the proxy asks for them. `bicraft-cli` uses the same setting.

For a server:

```sh needs-server
bicraft-cli serve --root reports --proxy http://proxy.example.com:8080 --no-proxy .example.com
```

## Trust the company's certificate

If the certificate is in the system's store, as company computers usually have it, there is nothing to do. Otherwise
put its file (PEM) somewhere and name it:

```sh
export BICRAFT_CA_FILE=/etc/ssl/company.pem
```

A database server that signed its own certificate is refused with a message that says so. Ask its administrator for
the certificate's file and name it in the same way. In the app, the connection to a database that asks for a user name also
takes it, as **Authority's file**.

## Settings

The first of these that is set wins: the app's setting (or `--proxy` for a server), `BICRAFT_PROXY`, then the
variables of the system, then the proxy of Windows' or macOS's settings (for the app and `bicraft-cli`, not for a server).

| Setting | Means |
|---|---|
| `BICRAFT_PROXY` | the proxy: `http://host:port`, `https://host:port`, or `socks5://host:port` for a SOCKS 5 one (`socks5h://` when it finds the names); `none` for no proxy at all |
| `BICRAFT_NO_PROXY` | hosts reached without it, separated by commas: `example.com` and all below it, an address, a range such as `10.0.0.0/8`, or `*` |
| `BICRAFT_PROXY_USER`, `BICRAFT_PROXY_PASSWORD` | the account on the proxy; `DOMAIN\user` for a Windows domain |
| `BICRAFT_CA_FILE` | the company's certificates, in one file |
| `BICRAFT_SYSTEM_CERTIFICATES=0` | leaves the system's certificates out |

Without a port, BIcraft takes 1080, or 443 for an `https` proxy.

## Limits

- Databases do not go through a proxy: PostgreSQL, MySQL, SQL Server, Oracle and the like are reached directly. If
  that fails, the error says so.
- The account is sent as the proxy asks for it: Basic, Digest or NTLM. A proxy that wants Kerberos alone is refused by
  name, and so is a SOCKS 4 one.
- An automatic configuration script (a PAC file) is not run: give the address to BIcraft. When a connection fails and your
  computer has such a script, the error says so.
- The computer's own addresses (`localhost`) never go through the proxy.

A server resolves names itself before it asks the proxy; a network that forbids this needs `--proxy-resolves`, whose
risk is explained in [the proxy, for developers](../dev/proxy.md#on-a-server), with
[Kubernetes](../dev/proxy.md#in-kubernetes).
