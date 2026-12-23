local HeaderAuth = { PRIORITY = 1000, VERSION = "1.0.0" }

function HeaderAuth:access(config)
  local key = kong.request.get_header("apikey")
  for _, candidate in ipairs(config.keys) do
    if key == candidate then
      kong.service.request.clear_header("apikey")
      return
    end
  end
  return kong.response.exit(401, { message = "Unauthorized" })
end

return HeaderAuth
