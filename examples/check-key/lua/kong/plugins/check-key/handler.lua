local Plugin = { PRIORITY = 1000, VERSION = "0.1.0" }

function Plugin:access(config)
  local key = kong.request.get_headers()[config.header]
  for _, candidate in ipairs(config.keys) do
    if key == candidate then
      kong.service.request.clear_header(config.header)
      return
    end
  end
  return kong.response.exit(401, { message = "Unauthorized" })
end

return Plugin
