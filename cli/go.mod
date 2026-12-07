module github.com/mirastacklabs-ai/clab-mira-rdma/cli

go 1.26.11

require (
	github.com/mirastacklabs-ai/clab-mira-rdma/gui v0.0.0
	github.com/mirastacklabs-ai/clab-mira-rdma/labs v0.0.0
	github.com/spf13/cobra v1.10.2
	golang.org/x/sys v0.50.0
	gopkg.in/yaml.v3 v3.0.1
)

require (
	github.com/inconshreveable/mousetrap v1.1.0 // indirect
	github.com/spf13/pflag v1.0.9 // indirect
)

replace github.com/mirastacklabs-ai/clab-mira-rdma/gui => ../gui

replace github.com/mirastacklabs-ai/clab-mira-rdma/labs => ../labs
