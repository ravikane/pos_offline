// Adds release signing to the Android project that `tauri android init` generates.
// Run after init, from the project root:  node scripts/android-signing.mjs
// It reads src-tauri/gen/android/keystore.properties, which must contain:
//   keyAlias=upload
//   password=<your keystore password>
//   storeFile=/full/path/to/upload-keystore.jks
// (Recipe from https://v2.tauri.app/distribute/sign/android/)
import fs from "node:fs";

const file = "src-tauri/gen/android/app/build.gradle.kts";
let gradle = fs.readFileSync(file, "utf8");

if (gradle.includes('signingConfigs.getByName("release")')) {
  console.log("Signing already configured.");
  process.exit(0);
}

const signing = `    signingConfigs {
        create("release") {
            val keystorePropertiesFile = rootProject.file("keystore.properties")
            val keystoreProperties = java.util.Properties()
            if (keystorePropertiesFile.exists()) {
                keystoreProperties.load(java.io.FileInputStream(keystorePropertiesFile))
            }
            keyAlias = keystoreProperties["keyAlias"] as String
            keyPassword = keystoreProperties["password"] as String
            storeFile = file(keystoreProperties["storeFile"] as String)
            storePassword = keystoreProperties["password"] as String
        }
    }
`;

const buildTypes = gradle.indexOf("    buildTypes {");
const release = gradle.indexOf('getByName("release") {');
if (buildTypes === -1 || release === -1) {
  console.error(`Could not find buildTypes / release block in ${file}. Tauri's template may have changed.`);
  process.exit(1);
}
gradle = gradle.replace('getByName("release") {', 'getByName("release") {\n            signingConfig = signingConfigs.getByName("release")');
gradle = gradle.replace("    buildTypes {", signing + "    buildTypes {");
fs.writeFileSync(file, gradle);
console.log("Release signing added to", file);
