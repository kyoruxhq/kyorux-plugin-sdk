return {
  name = "check-key",
  fields = {
    { config = {
        type = "record",
        fields = {
          { header = { type = "string", default = "x-api-key" } },
          { keys = { type = "array", required = true, elements = { type = "string" } } },
        },
    } },
  },
}
