local http = require "resty.http"
local json = require "cjson.safe"
local HttpAuth = { PRIORITY = 1000, VERSION = "1.0.0" }

local function unavailable()
  return kong.response.exit(503, { message = "Authentication service unavailable" })
end

function HttpAuth:access(config)
  local token = kong.request.get_header("authorization")
  if not token or token == "" then
    return kong.response.exit(401, { message = "Unauthorized" })
  end

  local client = http.new()
  client:set_timeout(5000)
  local response = client:request_uri(config.url, {
    method = "POST",
    headers = { Authorization = token, ["User-Agent"] = "http-auth/1.0.0" },
    body = "",
    keepalive = false,
  })
  if not response then
    return unavailable()
  end
  if response.status == 401 or response.status == 403 then
    return kong.response.exit(response.status, { message = "Unauthorized" })
  end
  if response.status ~= 200 then
    return unavailable()
  end
  local identity = json.decode(response.body)
  if type(identity) ~= "table" or type(identity.consumer) ~= "string" then
    return unavailable()
  end
  local consumer = kong.db.consumers:select_by_username(identity.consumer)
  if not consumer then
    return unavailable()
  end
  kong.client.authenticate(consumer)
  kong.service.request.clear_header("authorization")
  kong.service.request.set_header("X-Consumer-ID", consumer.id)
  kong.service.request.set_header("X-Consumer-Username", consumer.username)
  if consumer.custom_id and consumer.custom_id ~= ngx.null then
    kong.service.request.set_header("X-Consumer-Custom-ID", consumer.custom_id)
  else
    kong.service.request.clear_header("X-Consumer-Custom-ID")
  end
end

return HttpAuth
