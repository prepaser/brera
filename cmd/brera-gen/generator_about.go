package main

import (
	"fmt"

	"github.com/BurntSushi/toml"
)

func loadAboutMetadata() (pageData, error) {
	manifest, err := readAsset("Cargo.toml")
	if err != nil {
		return pageData{}, err
	}
	version, license, err := workspacePackageMetadata(string(manifest))
	if err != nil {
		return pageData{}, err
	}
	projectLicense, err := readAsset("LICENSE")
	if err != nil {
		return pageData{}, err
	}
	fontLicense, err := readAsset("runtime/fonts/OFL-1.1.txt")
	if err != nil {
		return pageData{}, err
	}
	notices, err := readAsset("runtime/THIRD_PARTY_NOTICES")
	if err != nil {
		return pageData{}, err
	}
	return pageData{
		ThirdPartyNotices: string(notices),
		Version:           version, LicenseID: license,
		LicenseText: string(projectLicense), FontLicense: string(fontLicense),
	}, nil
}

func workspacePackageMetadata(manifest string) (string, string, error) {
	var data struct {
		Workspace struct {
			Package struct {
				Version string `toml:"version"`
				License string `toml:"license"`
			} `toml:"package"`
		} `toml:"workspace"`
	}
	if _, err := toml.Decode(manifest, &data); err != nil {
		return "", "", fmt.Errorf("invalid Cargo.toml: %w", err)
	}
	if data.Workspace.Package.Version == "" || data.Workspace.Package.License == "" {
		return "", "", fmt.Errorf("workspace.package requires version and license")
	}
	return data.Workspace.Package.Version, data.Workspace.Package.License, nil
}
