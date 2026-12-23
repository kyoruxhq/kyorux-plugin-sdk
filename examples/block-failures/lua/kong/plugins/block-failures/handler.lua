local Plugin = { PRIORITY = 3000, VERSION = "0.1.0" }

local ipmatcher = require "resty.ipmatcher"

local function client_key()
  local address = kong.client.get_forwarded_ip()
  local ipv4 = ipmatcher.parse_ipv4(address)
  if ipv4 then return tostring(ipv4) end
  local ipv6 = ipmatcher.parse_ipv6(address)
  if not ipv6 then return address end
  if ipv6[1] == 0 and ipv6[2] == 0 and ipv6[3] == 0xffff then
    return tostring(ipv6[4])
  end
  return string.format("%08x%08x/64", ipv6[1], ipv6[2])
end

local function key()
  return "recipe:failures:" .. client_key()
end

function Plugin:access(config)
  if (ngx.shared.kong:get(key()) or 0) >= config.failures then
    return kong.response.exit(429, { message = "Too many failed attempts" })
  end
end

function Plugin:log(config)
  if kong.response.get_status() == 401 then
    ngx.shared.kong:incr(key(), 1, 0, config.window_seconds)
  end
end

return Plugin
