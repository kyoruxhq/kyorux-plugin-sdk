return {
  name = "block-requests",
  fields = {
    { config = {
        type = "record",
        fields = {
          { methods = { type = "set", default = {  }, elements = { type = "string", one_of = { "GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "TRACE" } } } },
          { paths = { type = "array", default = {  }, elements = { type = "string" } } },
        },
    } },
  },
}
