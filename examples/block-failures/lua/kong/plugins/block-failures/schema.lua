return {
  name = "block-failures",
  fields = {
    { config = {
        type = "record",
        fields = {
          { failures = { type = "integer", default = 10, between = { 1, 1000000 } } },
          { window_seconds = { type = "integer", default = 60, between = { 1, 86400 } } },
        },
    } },
  },
}
