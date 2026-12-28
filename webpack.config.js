const path = require("path");
const BundleTracker = require("webpack-bundle-tracker");
// eslint-disable-next-line import/no-extraneous-dependencies
const autoprefixer = require("autoprefixer");
// eslint-disable-next-line import/no-extraneous-dependencies
const CssMinimizerPlugin = require("css-minimizer-webpack-plugin");
// eslint-disable-next-line import/no-extraneous-dependencies
const MiniCssExtractPlugin = require("mini-css-extract-plugin");
// eslint-disable-next-line import/no-extraneous-dependencies
const sass = require("sass");

module.exports = (env, argv = {}) => {
  const isProduction = argv.mode === "production";

  return {
    context: __dirname,

    entry: {
      main: "./apda/assets/js/index",
      "immaculate-grid": "./apda/assets/css/immaculate-grid.scss",
      "link-race": "./apda/assets/css/link-race.scss",
      "tab-cards": "./apda/assets/css/tab-cards.scss",
    },

    output: {
      path: path.resolve(__dirname, "apda/assets/webpack_bundles/"),
      publicPath: "/static/webpack_bundles/",
      filename: "[name]-[contenthash].js",
      chunkFilename: "[name]-[contenthash].js",
      clean: true,
    },

    plugins: [
      new BundleTracker({
        filename: process.env.WEBPACK_STATS_FILE || "webpack-stats.json",
      }),
      new MiniCssExtractPlugin({
        filename: "[name]-[contenthash].css",
        chunkFilename: "[name]-[contenthash].css",
      }),
    ],

    optimization: {
      minimizer: ["...", new CssMinimizerPlugin()],
    },

    module: {
      rules: [
        {
          test: /\.(woff2?|ttf|eot)$/,
          type: "asset/resource",
        },
        {
          test: /\.css$/,
          use: [MiniCssExtractPlugin.loader, "css-loader"],
        },

        {
          test: /\.scss$/,
          use: [
            MiniCssExtractPlugin.loader,
            "css-loader",
            {
              loader: "postcss-loader",
              options: {
                postcssOptions: {
                  plugins: [autoprefixer],
                },
              },
            },
            {
              loader: "sass-loader",
              options: {
                implementation: sass,
              },
            },
          ],
        },

        {
          test: /\.jsx?$/,
          exclude: /node_modules/,
          use: {
            loader: "babel-loader",
            options: { presets: ["@babel/preset-env"] },
          },
        },
      ],
    },

    resolve: {
      extensions: [".js", ".jsx"],
      alias: { jQuery: "jquery" },
    },

    devtool: isProduction ? false : "source-map",

    ignoreWarnings: [
      {
        module: /node_modules/,
      },
    ],
  };
};
