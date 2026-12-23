local Plugin = { PRIORITY = 2000, VERSION = "0.1.0" }

function Plugin:access(config)
  for _, method in ipairs(config.methods) do
    if kong.request.get_method() == method then
      return kong.response.exit(405, { message = "Method not allowed" })
    end
  end
  if #config.paths == 0 then return end
  local path = kong.request.get_path()
  if path:find("[%%;\\%c]") then
    return kong.response.exit(400, { message = "Bad path" })
  end
  for _, blocked in ipairs(config.paths) do
    local prefix = blocked:gsub("/+$", "")
    if path == prefix or path:sub(1, #prefix + 1) == prefix .. "/" then
      return kong.response.exit(403, { message = "Forbidden" })
    end
  end
end

return Plugin
