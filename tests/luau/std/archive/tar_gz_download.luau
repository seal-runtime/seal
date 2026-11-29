local tar = require("@std/archive/tar")
local env = require("@std/env")
local fs = require("@std/fs")
local format = require("@std/io/format")
local json = require("@std/serde/json")
local http = require("@std/net/http")
local process = require("@std/process")
local str = require("@std/str")

if env.os ~= "Linux" then
    return
end

if _RUNTIME.version.display == "0.8.2" then
    -- HACK: cant run prev bin on old glibc mismatch
    -- if u see this dm me otherwise temp solution lives forever
    return
end

format.defaults {
    max_depth = 2,
    indent_spaces = 2,
}

const endpoint = "https://api.github.com/repos/seal-runtime/seal/releases"

const temp_path = fs.path.join(script:parent(), "temp")
fs.dir.ensure(temp_path, true)

const cache_path = fs.path.join(temp_path, "cache.json")
const tar_path = fs.path.join(temp_path, "seal_release.tar.gz")
const temp_seal_path = fs.path.join(temp_path, "seal")

type Release = {
    prerelease: boolean,
    assets: { Asset },
}

--- The releases GitHub lists, newest first.
type ReleaseInfo = { Release }

type Asset = {
    browser_download_url: string,
    content_type: string,
    name: string
}

local data: ReleaseInfo
if fs.path.exists(cache_path) then
    data = json.readfile(cache_path) :: ReleaseInfo
else
    const result = http.get {
        url = endpoint,
        headers = {
            accept = "application/vnd.github+json",
            ["X-GitHub-Api-Version"] = "2026-03-10"
        }
    }
    
    data = result:expect_json<<ReleaseInfo>>()
    json.writefile(cache_path, data :: any)
end

local bytes: buffer
if fs.path.exists(tar_path) then
    bytes = fs.readbytes(tar_path)
else
    -- print(data[1].assets[1].browser_download_url)
    -- skip the luwu-latest prerelease: this test checks the newest stable release
    local latest_release: Release? = nil
    for _, release in data do
        if not release.prerelease then
            latest_release = release
            break
        end
    end
    assert(latest_release, "can't find latest release")
    
    const arch_str = if env.arch == "x86_64" then "x64" elseif env.arch == "aarch64" then "arm64" else nil
    if not arch_str then
        return -- no released linux build for this arch to compatibility-check against
    end

    local url_to_download: string?
    for _, asset in latest_release.assets do
        if
            str.endswith(asset.name, ".tar.gz")
            and string.find(asset.name, "linux")
            and string.find(asset.name, arch_str)
            and not string.find(asset.name, "android")
        then
            url_to_download = asset.browser_download_url
            break
        end
    end
    if not url_to_download then
        return -- no released linux-{arch_str} build to compatibility-check against yet
    end
    
    const response = http.get {
        url = url_to_download,
        max_body_size = fs.filesize.megabytes(35)
    }
    assert(response.ok, "cannot download bc error response, got " .. format(response.status))
    
    bytes = buffer.fromstring(response.body)
    fs.writefile(tar_path, bytes)
end
assert(bytes, "can't get buffer")

const archive = tar.gz.load(bytes)
const seal_data = archive:get("seal")
if seal_data then
    assert(seal_data.type == "File")
    const exe_bytes = seal_data:expect_file():contents()
    fs.writefile(temp_seal_path, exe_bytes)
    process.shell(`chmod +x {temp_seal_path}`):unwrap()
    const result = process.run {
        program = temp_seal_path,
        args = { "--help" },
    }
    assert(result.ok, `download reponse not successful? (got {result.stderr})`)
    assert(string.match(result.out, "cutest"), "seal --help doesn't have 'cutest' in it anymore?")
end

fs.dir.try_remove(temp_path)
