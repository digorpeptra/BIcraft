# Certificates

HTTPS on the server's own port, certificates asked of those who connect, and your company's own authority. If a proxy in front of
the server holds the certificate, you may need none of this.

- [HTTPS](#https)
- [Ask each client for a certificate](#ask-each-client-for-a-certificate)
- [Certificates taken back](#certificates-taken-back)
- [Tokens tied to a certificate](#tokens-tied-to-a-certificate)
- [Your company's own authority](#your-companys-own-authority)
- [Limits](#limits)

## HTTPS

```sh needs-server
bicraft-cli serve --root reports --listen 0.0.0.0:7878 --public-url https://bi.example.com:7878 \
  --tls-cert bi.pem --tls-key bi.key --api-tokens tokens.json --reader-grant token:ana=shop
```

`bi.pem` holds the certificate, then those that lead to its authority; `bi.key` its private key, without a password. The port then
speaks HTTPS only, in TLS 1.2 or 1.3. The start is refused, with the file's name, when one cannot be read or the two do not go
together.

**Renewal needs no restart**: the files are looked at every 5 seconds, and new connections get the new certificate. If the new
files are wrong, the former certificate stays and the log says why.

`--metrics-tls` puts the same certificate on the port of the [figures](monitoring.md).

## Ask each client for a certificate

| Setting | Does |
|---|---|
| `--tls-client-ca ca.pem` | asks each client for a certificate; one that is shown must come from these authorities. **It stays optional** |
| `--tls-require-client-cert` | refuses the connection of a client that shows none |

A certificate opens nothing by itself: the caller still signs in. With `--tls-require-client-cert`, browsers need one installed, and
so do programs that ask `/healthz`: let them ask the port of `--metrics-listen`, which never requires one.

## Certificates taken back

- **By a list**: `--tls-client-crl list.pem`, once for each authority. A certificate on a list is refused. So is **one that no list
  covers**: with several authorities, give a list for each. A list past its date still counts. A new list applies within
  5 seconds.
- **By asking the authority** (OCSP): `--tls-client-ocsp prefer` or `require`. A certificate the authority calls revoked or unknown is
  refused by both. When it does not answer, `prefer` goes by the lists, and lets in when there is none; `require` refuses. An
  answer is kept an hour at most.

Connections already open are not checked again.

## Tokens tied to a certificate

A provider can tie an access token to its owner's certificate, so that a stolen token is useless (RFC 8705). The server always
respects it: such a token is refused without that certificate. `--require-bound-tokens` refuses the provider's tokens that are
**not** tied; it does not concern the server's own tokens.

The certificate is the one of `--tls-client-ca`. Behind a proxy that holds the HTTPS, the proxy says its SHA-256 in the header
`X-Client-Cert-S256` (`--proxy-cert-header`), believed from the address of `--trusted-proxy` only. The proxy must remove this
header from what clients send.

## Your company's own authority

If your servers have certificates signed by your company, or your network opens HTTPS and signs it again, name the authority once:

```sh needs-server
BICRAFT_CA_FILE=/etc/bicraft/company.pem bicraft-cli serve --root reports --api-tokens tokens.json --grant token:ci=shop
```

Every connection BIcraft makes then trusts it besides the public ones and those of the system: to identity providers, to
databases, to the web. **Certificates are always checked: no setting turns that off.** An identity provider can be held to one
authority alone, with `"ca_file"` in its entry of [the settings file](auth.md#the-settings-file). The file is read at the start.

## Limits

- The log does not say why OCSP refused a certificate.
- OCSP is asked over plain HTTP, about the client's own certificate, not about the authorities between.
- A certificate is asked for on the whole port: not for one workspace.

Which algorithms, which order, which bounds: [the note for developers](../dev/auth.md#certificate-bound-tokens-rfc-8705).
