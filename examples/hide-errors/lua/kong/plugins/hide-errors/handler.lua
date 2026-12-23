local Plugin = { PRIORITY = 700, VERSION = "0.1.0" }

local json = require "cjson"

function Plugin:header_filter()
  kong.ctx.plugin.hide = kong.response.get_status() >= 500
  if kong.ctx.plugin.hide then
    kong.response.set_header("content-type", "application/json; charset=utf-8")
    kong.response.clear_header("content-encoding")
    kong.response.clear_header("etag")
    kong.response.clear_header("content-length")
  end
end

function Plugin:body_filter(config)
  if kong.ctx.plugin.hide then
    ngx.arg[1] = ngx.arg[2] and json.encode({ message = config.message }) or ""
  end
end

return Plugin
