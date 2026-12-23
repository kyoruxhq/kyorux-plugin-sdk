return {
  name = "hide-errors",
  fields = {
    { config = {
        type = "record",
        fields = {
          { message = { type = "string", default = "Service error" } },
        },
    } },
  },
}
