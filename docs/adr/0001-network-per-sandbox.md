# One isolated network per Sandbox

Each Sandbox gets its own host-only network with no route to the internet; the Proxy listening on the Host's address on that network is the only way out. We chose this over one shared network so Sandboxes cannot reach each other and one Sandbox's Proxy token and injected credentials stay out of reach of the others. The cost is a network to create and delete per run, and a name hash that can collide, which fails at creation and is fixed by renaming a Sandbox.
