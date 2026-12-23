return {
  name = "header-auth",
  fields = {
    { config = {
        type = "record",
        fields = {
          { keys = { type = "array", required = true, elements = { type = "string" } } },
        },
    } },
  },
}
