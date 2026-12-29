# ard unbind

```sh
ard bind web ../web
ard unbind web                      # @web stands for nothing now
```

The directory itself stays as it is. If `ash` has the name, it is gone there, too. To give a
name to another directory, use `ard bind --force NAME DIR` instead.

## Arguments and options

{{options}}
