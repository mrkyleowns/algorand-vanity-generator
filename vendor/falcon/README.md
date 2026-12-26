# Falcon

The C code of the Falcon signature scheme, unchanged, as Algorand uses it for its Falcon-1024 accounts. It is licensed under the MIT license in [LICENSE](LICENSE).

Source: https://github.com/algorand/falcon, version v0.2.0, commit `19f185792c39326bebc173b2a100c2c247423be3`.

Left out: the tests, the Go code, and `deterministic.h` and `deterministic1024.c`, which carry no license notice. `src/falcon.rs` makes keys with `falcon_keygen_make` directly.
