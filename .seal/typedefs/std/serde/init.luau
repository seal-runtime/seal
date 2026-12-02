--[=[
Lib for serializing/deserializing/encoding/decoding different things.
]=]
local serde = {}

serde.json = require("@std/json")

serde.base64 = require("@std/serde/base64")

serde.toml = require("@std/serde/toml")

serde.yaml = require("@std/serde/yaml")

serde.lz4 = require("@std/serde/lz4")

serde.zstd = require("@std/serde/zstd")

serde.url = require("@std/serde/url")

serde.hex = require("@std/serde/hex")

serde.gzip = require("@std/serde/gzip")

serde.zlib = require("@std/serde/zlib")

serde.bz2 = require("@std/serde/bz2")

serde.xz = require("@std/serde/xz")

return serde