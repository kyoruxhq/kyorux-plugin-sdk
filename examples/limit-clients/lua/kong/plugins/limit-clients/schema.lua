return {
  name = "limit-clients",
  fields = {
    { config = {
        type = "record",
        fields = {
          { limit = { type = "integer", required = true, between = { 1, 1000000 } } },
          { window_seconds = { type = "integer", default = 60, between = { 1, 86400 } } },
        },
    } },
  },
}
