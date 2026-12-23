local Plugin = { PRIORITY = 800, VERSION = "0.1.0" }

function Plugin:access()
  local function set(name, entity)
    if entity and entity.name then
      kong.service.request.set_header(name, entity.name)
    else
      kong.service.request.clear_header(name)
    end
  end
  set("x-route-name", kong.router.get_route())
  set("x-service-name", kong.router.get_service())
end

return Plugin
