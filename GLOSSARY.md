# Sandbox

Runs applications and AI agents in isolated micro-VMs on a Mac, where every outbound request passes through a host-side proxy that decides what may leave and attaches real credentials, so nothing inside ever holds a real key.

## Language

**Sandbox**:
One isolated micro-VM started from a Config, identified by its name.
_Avoid_: VM, box, container (that is the runtime's word for the same thing)

**Config**:
The shareable file describing what a Sandbox looks like: image, command, repos, network rules, credentials, persistence.
_Avoid_: Manifest, sandbox file, profile

**Template**:
A published image that knows only how to start one tool; a Config adopts it by name and supplies every setting and Credential itself.
_Avoid_: Kit, preset, runner

**Agent**:
An AI tool run inside a Sandbox, usually via a Template.
_Avoid_: Bot, worker (except where a tool itself uses that word)

**Fleet**:
The set of currently running Sandboxes on the host.
_Avoid_: Cluster, pool

**Host**:
The Mac that runs Sandboxes and holds all real secrets.
_Avoid_: Outside, parent

**Guest**:
Everything inside a Sandbox; it only ever sees placeholders.
_Avoid_: Inside, child

## Egress control

**Proxy**:
The host-side process that is a Guest's only route out; it applies the Allowlist, Block rules and Credential injection.
_Avoid_: Firewall, filter

**Allowlist**:
The external endpoints a Sandbox may reach; everything else is denied by default.
_Avoid_: Whitelist, permissions list

**Block rule**:
A method-and-path pattern on an allowed endpoint that is refused anyway.
_Avoid_: Deny rule, blacklist

**Credential**:
A rule that makes the Proxy attach a real secret to requests for one endpoint.
_Avoid_: Key, token (those name the secret itself)

**Placeholder**:
The fake value a Guest sees in place of a real secret.
_Avoid_: Dummy key, mock token

**Secret source**:
Where the Host reads a real secret from: an environment variable, the macOS keychain or 1Password (an `op://` reference, read with `op read`).
_Avoid_: Vault, secret store

## Persistence and access

**State directory**:
The Host folder mapped into a Sandbox as its home, so tool state survives between runs.
_Avoid_: Volume, home mount

**Data directory**:
The Host folder under which all Sandboxes keep their state, logs, cloned repos and the CA.
_Avoid_: Config directory (it holds no configuration)

**Published port**:
A Guest port made reachable from the Host.
_Avoid_: Exposed port, forwarded port

**Gateway**:
The Host service that maps a Sandbox's name to a web address, so its Published port is reachable without a port number.
_Avoid_: Ingress, reverse proxy, router
